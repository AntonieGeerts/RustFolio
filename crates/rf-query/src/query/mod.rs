//! `WP_Query` (wp-includes/class-wp-query.php).
//!
//! [`WpQuery`] is always handled as an `Rc<WpQuery>` (PHP object-handle semantics): the
//! state lives in a `RefCell<QueryData>` and no borrow is held while hooks run, so hook
//! callbacks may freely read or mutate the query through [`crate::hooked_query`].
//!
//! Hooks that receive `&$this` in PHP get a snapshot ([`WpQuery::to_value`]) as their
//! extra argument; Rust callbacks should use [`crate::hooked_query`] to reach the real
//! object. For `pre_get_posts` / `parse_query` a callback may also return a modified
//! snapshot: changed `query_vars` are applied.

mod is;
mod looping;
mod posts;
mod search;

pub use is::get_default_feed;
pub use looping::PostData;
pub use posts::{
    PostsResult, get_posts, get_taxonomies_for_attachments, prime_post_caches,
    update_post_author_caches, update_post_caches,
};

use crate::state::{pop_hook_query, push_hook_query};
use crate::tax_query::{TaxQuery, php_append};
use crate::util::{arr, empty, empty_key, get, get_s, is_array, is_scalar, php_sort, to_map, vs};
use rf_core::hooks::{apply_filters, apply_filters_bool, do_action, do_action_ref, has_filter};
use rf_core::options::{get_option, get_option_str};
use rf_core::php::{absint, truthy, value_intval};
use rf_core::{Ctx, Map, Value, json};
use rf_models::users::date_query::DateQuery;
use rf_models::users::meta_query::MetaQuery;
use rf_models::{Comment, Post, Term, User};
use std::cell::{Ref, RefCell, RefMut};
use std::rc::Rc;

/// The `is_*` flags reset by `WP_Query::init_query_flags()`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct QueryFlags {
    pub is_single: bool,
    pub is_preview: bool,
    pub is_page: bool,
    pub is_archive: bool,
    pub is_date: bool,
    pub is_year: bool,
    pub is_month: bool,
    pub is_day: bool,
    pub is_time: bool,
    pub is_author: bool,
    pub is_category: bool,
    pub is_tag: bool,
    pub is_tax: bool,
    pub is_search: bool,
    pub is_feed: bool,
    pub is_comment_feed: bool,
    pub is_trackback: bool,
    pub is_home: bool,
    pub is_privacy_policy: bool,
    pub is_404: bool,
    pub is_paged: bool,
    pub is_admin: bool,
    pub is_attachment: bool,
    pub is_singular: bool,
    pub is_robots: bool,
    pub is_favicon: bool,
    pub is_sitemap: bool,
    pub is_posts_page: bool,
    pub is_post_type_archive: bool,
}

impl QueryFlags {
    /// `(name, value)` pairs in PHP declaration order.
    pub fn pairs(&self) -> [(&'static str, bool); 29] {
        [
            ("is_single", self.is_single),
            ("is_preview", self.is_preview),
            ("is_page", self.is_page),
            ("is_archive", self.is_archive),
            ("is_date", self.is_date),
            ("is_year", self.is_year),
            ("is_month", self.is_month),
            ("is_day", self.is_day),
            ("is_time", self.is_time),
            ("is_author", self.is_author),
            ("is_category", self.is_category),
            ("is_tag", self.is_tag),
            ("is_tax", self.is_tax),
            ("is_search", self.is_search),
            ("is_feed", self.is_feed),
            ("is_comment_feed", self.is_comment_feed),
            ("is_trackback", self.is_trackback),
            ("is_home", self.is_home),
            ("is_privacy_policy", self.is_privacy_policy),
            ("is_404", self.is_404),
            ("is_paged", self.is_paged),
            ("is_admin", self.is_admin),
            ("is_attachment", self.is_attachment),
            ("is_singular", self.is_singular),
            ("is_robots", self.is_robots),
            ("is_favicon", self.is_favicon),
            ("is_sitemap", self.is_sitemap),
            ("is_posts_page", self.is_posts_page),
            ("is_post_type_archive", self.is_post_type_archive),
        ]
    }
}

/// `$query->queried_object`.
#[derive(Debug, Clone)]
pub enum QueriedObject {
    Post(Post),
    Term(Term),
    /// A post type archive (`WP_Post_Type`), by name.
    PostType(String),
    User(User),
}

impl QueriedObject {
    /// The PHP-ish array form (for hooks / debugging).
    pub fn to_value(&self) -> Value {
        match self {
            QueriedObject::Post(p) => p.to_value(),
            QueriedObject::Term(t) => rf_models::terms::term_to_value(t),
            QueriedObject::PostType(n) => json!({ "name": n }),
            QueriedObject::User(u) => {
                json!({ "ID": u.id, "user_login": u.user_login, "user_nicename": u.user_nicename, "display_name": u.display_name })
            }
        }
    }
    pub fn as_post(&self) -> Option<&Post> {
        match self {
            QueriedObject::Post(p) => Some(p),
            _ => None,
        }
    }
    pub fn as_term(&self) -> Option<&Term> {
        match self {
            QueriedObject::Term(t) => Some(t),
            _ => None,
        }
    }
    pub fn as_user(&self) -> Option<&User> {
        match self {
            QueriedObject::User(u) => Some(u),
            _ => None,
        }
    }
    pub fn as_post_type(&self) -> Option<&str> {
        match self {
            QueriedObject::PostType(n) => Some(n),
            _ => None,
        }
    }
}

/// The state of a `WP_Query` object (all public PHP properties).
#[derive(Debug, Clone)]
pub struct QueryData {
    /// `$query` (`None` = unset).
    pub query: Option<Map<String, Value>>,
    pub query_vars: Map<String, Value>,
    pub tax_query: Option<TaxQuery>,
    pub meta_query: Option<MetaQuery>,
    pub date_query: Option<DateQuery>,
    /// `$queried_object`: `None` = unset, `Some(None)` = null.
    pub queried_object: Option<Option<QueriedObject>>,
    /// `$queried_object_id` (`None` = unset / null).
    pub queried_object_id: Option<i64>,
    pub request: Option<String>,
    /// `$posts` (for `fields => ids` / `id=>parent` the posts only carry `ID` / `post_parent`).
    pub posts: Vec<Post>,
    pub post_count: i64,
    pub current_post: i64,
    pub before_loop: bool,
    pub in_the_loop: bool,
    pub post: Option<Post>,
    pub comments: Vec<Comment>,
    pub comment_count: i64,
    pub current_comment: i64,
    pub comment: Option<Comment>,
    pub found_posts: i64,
    pub max_num_pages: i64,
    pub max_num_comment_pages: i64,
    pub flags: QueryFlags,
    /// `$is_embed` (not reset by `init_query_flags()`, like PHP).
    pub is_embed: bool,
    pub query_vars_hash: Option<String>,
    pub query_vars_changed: bool,
    pub thumbnails_cached: bool,
    pub allow_query_attachment_by_filename: bool,
    pub query_cache_key: String,
    pub(crate) stopwords: Option<Vec<String>>,
}

impl Default for QueryData {
    fn default() -> Self {
        QueryData {
            query: None,
            query_vars: Map::new(),
            tax_query: None,
            meta_query: None,
            date_query: None,
            queried_object: None,
            queried_object_id: None,
            request: None,
            posts: Vec::new(),
            post_count: 0,
            current_post: -1,
            before_loop: true,
            in_the_loop: false,
            post: None,
            comments: Vec::new(),
            comment_count: 0,
            current_comment: -1,
            comment: None,
            found_posts: 0,
            max_num_pages: 0,
            max_num_comment_pages: 0,
            flags: QueryFlags::default(),
            is_embed: false,
            query_vars_hash: None,
            query_vars_changed: true,
            thumbnails_cached: false,
            allow_query_attachment_by_filename: false,
            query_cache_key: String::new(),
            stopwords: None,
        }
    }
}

/// `WP_Query`.
#[derive(Debug, Default)]
pub struct WpQuery {
    d: RefCell<QueryData>,
}

/// `'' !== $v` (strict: anything but the empty string).
pub(crate) fn not_empty_str(v: &Value) -> bool {
    !matches!(v, Value::String(s) if s.is_empty())
}

/// `'' != $v` (PHP 8 loose: not "", null or false).
pub(crate) fn loose_ne_empty(v: &Value) -> bool {
    !matches!(v, Value::Null | Value::Bool(false)) && !matches!(v, Value::String(s) if s.is_empty())
}

/// PHP `preg_replace( '|[^0-9,-]|', '', $v )` (arrays are mapped element-wise).
fn keep_int_list_chars(v: &Value) -> Value {
    let f = |s: &str| {
        s.chars()
            .filter(|c| c.is_ascii_digit() || *c == ',' || *c == '-')
            .collect::<String>()
    };
    match v {
        Value::Array(a) => Value::Array(a.iter().map(|x| Value::String(f(&vs(x)))).collect()),
        Value::Object(m) => Value::Object(
            m.iter()
                .map(|(k, x)| (k.clone(), Value::String(f(&vs(x)))))
                .collect(),
        ),
        Value::Null => json!(""),
        other => Value::String(f(&vs(other))),
    }
}

/// PHP `checkdate()`.
pub fn checkdate(month: i64, day: i64, year: i64) -> bool {
    if !(1..=12).contains(&month) || day < 1 || !(1..=32767).contains(&year) {
        return false;
    }
    let leap = (year % 4 == 0 && year % 100 != 0) || year % 400 == 0;
    let dim = match month {
        2 => {
            if leap {
                29
            } else {
                28
            }
        }
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    };
    day <= dim
}

/// `wp_checkdate()`.
pub fn wp_checkdate(ctx: &Ctx, month: i64, day: i64, year: i64, source_date: &str) -> bool {
    let ok = checkdate(month, day, year);
    apply_filters_bool(ctx, "wp_checkdate", ok, &[json!(source_date)])
}

/// `md5( serialize( $v ) )` over a PHP array map.
pub(crate) fn md5_serialize(m: &Map<String, Value>) -> String {
    rf_core::util::md5_hex(rf_core::php::serialize(&Value::Object(m.clone())).as_bytes())
}

impl WpQuery {
    /// `new WP_Query()` (no query run).
    pub fn empty() -> Rc<WpQuery> {
        Rc::new(WpQuery::default())
    }

    /// `new WP_Query( $query )`: runs the query when `query` is not empty.
    pub fn new(ctx: &Ctx, query: &Value) -> Rc<WpQuery> {
        let q = WpQuery::empty();
        if truthy(query)
            && let Err(e) = q.query(ctx, query)
        {
            tracing::error!("WP_Query failed: {e}");
        }
        q
    }

    /// Read access to the query state.
    pub fn data(&self) -> Ref<'_, QueryData> {
        self.d.borrow()
    }

    /// Write access to the query state. Never hold it across calls into WordPress APIs.
    pub fn data_mut(&self) -> RefMut<'_, QueryData> {
        self.d.borrow_mut()
    }

    /// The `is_*` flags.
    pub fn flags(&self) -> QueryFlags {
        self.d.borrow().flags
    }

    /// `$query->posts`.
    pub fn posts(&self) -> Vec<Post> {
        self.d.borrow().posts.clone()
    }

    /// `$query->post`.
    pub fn post(&self) -> Option<Post> {
        self.d.borrow().post.clone()
    }

    /// `$query->request`.
    pub fn request(&self) -> Option<String> {
        self.d.borrow().request.clone()
    }

    pub fn found_posts(&self) -> i64 {
        self.d.borrow().found_posts
    }

    pub fn max_num_pages(&self) -> i64 {
        self.d.borrow().max_num_pages
    }

    pub fn post_count(&self) -> i64 {
        self.d.borrow().post_count
    }

    /// `$query->query_vars`.
    pub fn query_vars(&self) -> Map<String, Value> {
        self.d.borrow().query_vars.clone()
    }

    /// `$query->query` (`None` = unset).
    pub fn query_args(&self) -> Option<Map<String, Value>> {
        self.d.borrow().query.clone()
    }

    /// A snapshot of the object as a PHP-like array (the `$this` argument of hooks).
    pub fn to_value(&self) -> Value {
        let d = self.d.borrow();
        let mut m = Map::new();
        m.insert(
            "query".into(),
            d.query.clone().map(Value::Object).unwrap_or(Value::Null),
        );
        m.insert("query_vars".into(), Value::Object(d.query_vars.clone()));
        m.insert(
            "request".into(),
            d.request.clone().map(Value::String).unwrap_or(Value::Null),
        );
        m.insert("post_count".into(), json!(d.post_count));
        m.insert("current_post".into(), json!(d.current_post));
        m.insert("found_posts".into(), json!(d.found_posts));
        m.insert("max_num_pages".into(), json!(d.max_num_pages));
        m.insert("in_the_loop".into(), json!(d.in_the_loop));
        for (k, v) in d.flags.pairs() {
            m.insert(k.into(), json!(v));
        }
        m.insert("is_embed".into(), json!(d.is_embed));
        if let Some(t) = &d.tax_query {
            m.insert("tax_query".into(), t.to_value());
        }
        Value::Object(m)
    }

    /// Run `f` with this query on the hook stack (`&$this` for Rust callbacks).
    pub(crate) fn with_hook<R>(self: &Rc<Self>, ctx: &Ctx, f: impl FnOnce() -> R) -> R {
        push_hook_query(ctx, self.clone());
        let r = f();
        pop_hook_query(ctx);
        r
    }

    /// `do_action_ref_array( $tag, array( &$this ) )`.
    pub(crate) fn action_this(self: &Rc<Self>, ctx: &Ctx, tag: &str) {
        if !has_filter(ctx, tag) {
            self.with_hook(ctx, || do_action(ctx, tag, &[]));
            return;
        }
        let snap = self.to_value();
        let ret = self.with_hook(ctx, || do_action_ref(ctx, tag, snap.clone(), &[]));
        if let (Some(old), Some(new)) = (snap.get("query_vars"), ret.get("query_vars"))
            && old != new
            && let Value::Object(m) = new
        {
            self.d.borrow_mut().query_vars = m.clone();
        }
    }

    /// `apply_filters_ref_array( $tag, array( $value, &$this ) )`.
    pub(crate) fn filter_this(self: &Rc<Self>, ctx: &Ctx, tag: &str, value: Value) -> Value {
        if !has_filter(ctx, tag) {
            return apply_filters(ctx, tag, value, &[]);
        }
        let snap = self.to_value();
        self.with_hook(ctx, || apply_filters(ctx, tag, value, &[snap]))
    }

    /// String variant of [`Self::filter_this`].
    pub(crate) fn filter_this_str(self: &Rc<Self>, ctx: &Ctx, tag: &str, value: String) -> String {
        if !has_filter(ctx, tag) {
            return value;
        }
        vs(&self.filter_this(ctx, tag, Value::String(value)))
    }

    /// `WP_Query::init_query_flags()`.
    fn init_query_flags(d: &mut QueryData) {
        d.flags = QueryFlags::default();
    }

    /// `WP_Query::init()`.
    pub fn init(&self) {
        let mut d = self.d.borrow_mut();
        let is_embed = d.is_embed;
        *d = QueryData {
            is_embed,
            ..QueryData::default()
        };
    }

    /// `WP_Query::fill_query_vars()`.
    pub fn fill_query_vars(mut qv: Map<String, Value>) -> Map<String, Value> {
        const KEYS: [&str; 36] = [
            "error",
            "m",
            "p",
            "post_parent",
            "subpost",
            "subpost_id",
            "attachment",
            "attachment_id",
            "name",
            "pagename",
            "page_id",
            "second",
            "minute",
            "hour",
            "day",
            "monthnum",
            "year",
            "w",
            "category_name",
            "tag",
            "cat",
            "tag_id",
            "author",
            "author_name",
            "feed",
            "tb",
            "paged",
            "meta_key",
            "meta_value",
            "preview",
            "s",
            "sentence",
            "title",
            "fields",
            "menu_order",
            "embed",
        ];
        const ARRAY_KEYS: [&str; 16] = [
            "category__in",
            "category__not_in",
            "category__and",
            "post__in",
            "post__not_in",
            "post_name__in",
            "tag__in",
            "tag__not_in",
            "tag__and",
            "tag_slug__in",
            "tag_slug__and",
            "post_parent__in",
            "post_parent__not_in",
            "author__in",
            "author__not_in",
            "search_columns",
        ];
        for k in KEYS {
            if qv.get(k).is_none_or(Value::is_null) {
                qv.insert(k.into(), json!(""));
            }
        }
        for k in ARRAY_KEYS {
            if qv.get(k).is_none_or(Value::is_null) {
                qv.insert(k.into(), json!([]));
            }
        }
        qv
    }

    /// `WP_Query::parse_query_vars()`.
    pub fn parse_query_vars(self: &Rc<Self>, ctx: &Ctx) {
        self.parse_query(ctx, &Value::Null);
    }

    /// `WP_Query::parse_query( $query )`.
    pub fn parse_query(self: &Rc<Self>, ctx: &Ctx, query: &Value) {
        if truthy(query) {
            self.init();
            let parsed = to_map(&rf_core::util::wp_parse_args(query, &json!({})));
            let mut d = self.d.borrow_mut();
            d.query = Some(parsed.clone());
            d.query_vars = parsed;
        } else {
            let mut d = self.d.borrow_mut();
            if d.query.is_none() {
                d.query = Some(d.query_vars.clone());
            }
        }
        let mut qv = Self::fill_query_vars(std::mem::take(&mut self.d.borrow_mut().query_vars));
        let query_arg = self.d.borrow().query.clone().unwrap_or_default();
        let mut f = self.d.borrow().flags;
        self.d.borrow_mut().query_vars_changed = true;

        if !empty_key(&qv, "robots") {
            f.is_robots = true;
        } else if !empty_key(&qv, "favicon") {
            f.is_favicon = true;
        } else if !empty_key(&qv, "sitemap") {
            f.is_sitemap = true;
        }

        let p = get(&qv, "p");
        if !is_scalar(&p) || value_intval(&p) < 0 {
            qv.insert("p".into(), json!(0));
            qv.insert("error".into(), json!("404"));
        } else {
            qv.insert("p".into(), json!(value_intval(&p)));
        }
        for k in ["page_id", "year", "monthnum", "day", "w"] {
            let v = get(&qv, k);
            qv.insert(k.into(), json!(if is_scalar(&v) { absint(&v) } else { 0 }));
        }
        let m = get(&qv, "m");
        qv.insert(
            "m".into(),
            json!(if is_scalar(&m) {
                vs(&m)
                    .chars()
                    .filter(|c| c.is_ascii_digit())
                    .collect::<String>()
            } else {
                String::new()
            }),
        );
        let paged = get(&qv, "paged");
        qv.insert(
            "paged".into(),
            json!(if is_scalar(&paged) { absint(&paged) } else { 0 }),
        );
        let cat = keep_int_list_chars(&get(&qv, "cat"));
        qv.insert("cat".into(), cat);
        let author = get(&qv, "author");
        qv.insert(
            "author".into(),
            if is_scalar(&author) {
                keep_int_list_chars(&author)
            } else {
                json!("")
            },
        );
        for k in ["pagename", "name", "title"] {
            let v = get(&qv, k);
            qv.insert(
                k.into(),
                json!(if is_scalar(&v) {
                    vs(&v)
                        .trim_matches([' ', '\t', '\n', '\r', '\0', '\x0B'])
                        .to_string()
                } else {
                    String::new()
                }),
            );
        }
        for k in ["hour", "minute", "second", "menu_order"] {
            let v = get(&qv, k);
            if is_scalar(&v) && not_empty_str(&v) {
                qv.insert(k.into(), json!(absint(&v)));
            } else {
                qv.insert(k.into(), json!(""));
            }
        }
        let s = get(&qv, "s");
        if !is_scalar(&s) || (truthy(&s) && vs(&s).len() > 1600) {
            qv.insert("s".into(), json!(""));
        }
        let subpost = get(&qv, "subpost");
        if is_scalar(&subpost) && loose_ne_empty(&subpost) {
            qv.insert("attachment".into(), subpost);
        }
        let subpost_id = get(&qv, "subpost_id");
        if is_scalar(&subpost_id) && loose_ne_empty(&subpost_id) {
            qv.insert("attachment_id".into(), subpost_id);
        }
        let aid = get(&qv, "attachment_id");
        qv.insert(
            "attachment_id".into(),
            json!(if is_scalar(&aid) { absint(&aid) } else { 0 }),
        );

        if not_empty_str(&get(&qv, "attachment")) || !empty_key(&qv, "attachment_id") {
            f.is_single = true;
            f.is_attachment = true;
        } else if not_empty_str(&get(&qv, "name")) || truthy(&get(&qv, "p")) {
            f.is_single = true;
        } else if not_empty_str(&get(&qv, "pagename")) || !empty_key(&qv, "page_id") {
            f.is_page = true;
            f.is_single = false;
        } else {
            if query_arg.get("s").is_some_and(|v| !v.is_null()) {
                f.is_search = true;
            }
            for k in ["second", "minute", "hour"] {
                if not_empty_str(&get(&qv, k)) {
                    f.is_time = true;
                    f.is_date = true;
                }
            }
            let (year, monthnum, day) = (
                value_intval(&get(&qv, "year")),
                value_intval(&get(&qv, "monthnum")),
                value_intval(&get(&qv, "day")),
            );
            if day != 0 && !f.is_date {
                let date = format!("{year:04}-{monthnum:02}-{day:02}");
                if monthnum != 0 && year != 0 && !wp_checkdate(ctx, monthnum, day, year, &date) {
                    qv.insert("error".into(), json!("404"));
                } else {
                    f.is_day = true;
                    f.is_date = true;
                }
            }
            if monthnum != 0 && !f.is_date {
                if 12 < monthnum {
                    qv.insert("error".into(), json!("404"));
                } else {
                    f.is_month = true;
                    f.is_date = true;
                }
            }
            if year != 0 && !f.is_date {
                f.is_year = true;
                f.is_date = true;
            }
            let m = get_s(&qv, "m");
            if truthy(&json!(m)) {
                f.is_date = true;
                if m.len() > 9 {
                    f.is_time = true;
                } else if m.len() > 7 {
                    f.is_day = true;
                } else if m.len() > 5 {
                    f.is_month = true;
                } else {
                    f.is_year = true;
                }
            }
            if truthy(&get(&qv, "w")) {
                f.is_date = true;
            }
            {
                let mut d = self.d.borrow_mut();
                d.query_vars_hash = None;
                d.flags = f;
            }
            self.parse_tax_query(ctx, &mut qv);
            f = self.d.borrow().flags;
            let queries: Vec<Value> = self
                .d
                .borrow()
                .tax_query
                .as_ref()
                .map(|t| t.queries.values().cloned().collect())
                .unwrap_or_default();
            for tq in queries {
                let Value::Object(tq) = tq else { continue };
                if let Some(op) = tq.get("operator")
                    && !op.is_null()
                    && vs(op) != "NOT IN"
                {
                    match get_s(&tq, "taxonomy").as_str() {
                        "category" => f.is_category = true,
                        "post_tag" => f.is_tag = true,
                        _ => f.is_tax = true,
                    }
                }
            }
            let author = get(&qv, "author");
            f.is_author = !(empty(&author) || vs(&author) == "0");
            if not_empty_str(&get(&qv, "author_name")) {
                f.is_author = true;
            }
            let pt = get(&qv, "post_type");
            if truthy(&pt)
                && !is_array(&pt)
                && let Some(obj) = rf_models::post_types::get_post_type_object(ctx, &vs(&pt))
                && truthy(&obj.has_archive)
            {
                f.is_post_type_archive = true;
            }
            if f.is_post_type_archive
                || f.is_date
                || f.is_author
                || f.is_category
                || f.is_tag
                || f.is_tax
            {
                f.is_archive = true;
            }
        }

        let mut is_embed = self.d.borrow().is_embed;
        if loose_ne_empty(&get(&qv, "feed")) {
            f.is_feed = true;
        }
        if loose_ne_empty(&get(&qv, "embed")) {
            is_embed = true;
        }
        if loose_ne_empty(&get(&qv, "tb")) {
            f.is_trackback = true;
        }
        let paged = get(&qv, "paged");
        if loose_ne_empty(&paged) && value_intval(&paged) > 1 {
            f.is_paged = true;
        }
        if loose_ne_empty(&get(&qv, "preview")) {
            f.is_preview = true;
        }
        if ctx.is_admin() {
            f.is_admin = true;
        }
        let feed = get_s(&qv, "feed");
        if feed.contains("comments-") {
            qv.insert("feed".into(), json!(feed.replace("comments-", "")));
            qv.insert("withcomments".into(), json!(1));
        }
        f.is_singular = f.is_single || f.is_page || f.is_attachment;
        if f.is_feed
            && (!empty_key(&qv, "withcomments")
                || (empty_key(&qv, "withoutcomments") && f.is_singular))
        {
            f.is_comment_feed = true;
        }
        let rest_main = ctx.env().rest_request && crate::state::is_the_main_query(ctx, self);
        if !(f.is_singular
            || f.is_archive
            || f.is_search
            || f.is_feed
            || rest_main
            || f.is_trackback
            || f.is_404
            || f.is_admin
            || f.is_robots
            || f.is_favicon
            || f.is_sitemap)
        {
            f.is_home = true;
        }

        if f.is_home
            && get_option_str(ctx, "show_on_front") == "page"
            && truthy(&get_option(ctx, "page_on_front"))
        {
            let mut q = to_map(&rf_core::util::wp_parse_args(
                &Value::Object(query_arg.clone()),
                &json!({}),
            ));
            if q.get("pagename")
                .is_some_and(|v| matches!(v, Value::String(s) if s.is_empty()))
            {
                q.shift_remove("pagename");
            }
            q.shift_remove("embed");
            if q.is_empty()
                || q.keys()
                    .all(|k| ["preview", "page", "paged", "cpage"].contains(&k.as_str()))
            {
                f.is_page = true;
                f.is_home = false;
                qv.insert("page_id".into(), get_option(ctx, "page_on_front"));
                if !empty_key(&qv, "paged") {
                    let pg = get(&qv, "paged");
                    qv.insert("page".into(), pg);
                    qv.shift_remove("paged");
                }
            }
        }

        let page_for_posts = value_intval(&get_option(ctx, "page_for_posts"));
        let privacy_id = value_intval(&get_option(ctx, "wp_page_for_privacy_policy"));
        if not_empty_str(&get(&qv, "pagename")) {
            let pagename = get_s(&qv, "pagename");
            let mut qo = rf_models::posts::query::get_page_by_path(ctx, &pagename, &["page"])
                .unwrap_or(None);
            if let Some(o) = &qo
                && o.post_type == "attachment"
            {
                let ps = get_option_str(ctx, "permalink_structure");
                static POSTNAME: once_cell::sync::Lazy<regex::Regex> = once_cell::sync::Lazy::new(|| {
                    regex::Regex::new(r"^[^%]*%(?:postname)%").expect("valid regex")
                });
                if POSTNAME.is_match(&ps)
                    && let Ok(Some(post)) =
                        rf_models::posts::query::get_page_by_path(ctx, &pagename, &["post"])
                {
                    qo = Some(post);
                    f.is_page = false;
                    f.is_single = true;
                }
            }
            {
                let mut d = self.d.borrow_mut();
                match qo {
                    Some(o) => {
                        d.queried_object_id = Some(o.id as i64);
                        d.queried_object = Some(Some(QueriedObject::Post(o)));
                    }
                    None => d.queried_object = None,
                }
            }
            let qoid = self.d.borrow().queried_object_id;
            if get_option_str(ctx, "show_on_front") == "page"
                && qoid.is_some_and(|id| page_for_posts == id)
            {
                f.is_page = false;
                f.is_home = true;
                f.is_posts_page = true;
            }
            if qoid.is_some_and(|id| privacy_id != 0 && privacy_id == id) {
                f.is_privacy_policy = true;
            }
        }
        let page_id = value_intval(&get(&qv, "page_id"));
        if page_id != 0 {
            if get_option_str(ctx, "show_on_front") == "page" && page_for_posts == page_id {
                f.is_page = false;
                f.is_home = true;
                f.is_posts_page = true;
            }
            if privacy_id != 0 && privacy_id == page_id {
                f.is_privacy_policy = true;
            }
        }

        let pt = get(&qv, "post_type");
        if truthy(&pt) {
            if is_array(&pt) {
                let mut list: Vec<Value> = crate::util::array_unique(arr(&pt))
                    .iter()
                    .map(|v| json!(rf_formatting::sanitize::sanitize_key(ctx, &vs(v))))
                    .collect();
                php_sort(&mut list);
                qv.insert("post_type".into(), Value::Array(list));
            } else {
                qv.insert(
                    "post_type".into(),
                    json!(rf_formatting::sanitize::sanitize_key(ctx, &vs(&pt))),
                );
            }
        }
        let ps = get(&qv, "post_status");
        if truthy(&ps) {
            if is_array(&ps) {
                let mut list: Vec<Value> = crate::util::array_unique(arr(&ps))
                    .iter()
                    .map(|v| json!(rf_formatting::sanitize::sanitize_key(ctx, &vs(v))))
                    .collect();
                php_sort(&mut list);
                qv.insert("post_status".into(), Value::Array(list));
            } else {
                let s: String = vs(&ps)
                    .chars()
                    .filter(|c| {
                        c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '_' | ',' | '-')
                    })
                    .collect();
                qv.insert("post_status".into(), json!(s));
            }
        }
        if f.is_posts_page && empty_key(&qv, "withcomments") {
            f.is_comment_feed = false;
        }
        f.is_singular = f.is_single || f.is_page || f.is_attachment;
        let is404 = matches!(get(&qv, "error"), Value::String(ref s) if s == "404")
            || matches!(get(&qv, "error"), Value::Number(ref n) if n.as_i64() == Some(404));
        {
            let mut d = self.d.borrow_mut();
            d.flags = f;
            d.is_embed = is_embed;
        }
        if is404 {
            self.d.borrow_mut().query_vars = qv.clone();
            self.set_404(ctx);
            qv = std::mem::take(&mut self.d.borrow_mut().query_vars);
        }
        {
            let mut d = self.d.borrow_mut();
            d.is_embed = d.is_embed && (d.flags.is_singular || d.flags.is_404);
            d.query_vars_hash = Some(md5_serialize(&qv));
            d.query_vars = qv;
            d.query_vars_changed = false;
        }
        self.action_this(ctx, "parse_query");
    }

    /// `WP_Query::parse_tax_query( &$query_vars )`.
    pub fn parse_tax_query(self: &Rc<Self>, ctx: &Ctx, qv: &mut Map<String, Value>) {
        let (is_singular, changed) = {
            let d = self.d.borrow();
            (d.flags.is_singular, d.query_vars_changed)
        };
        let mut tax_query: Map<String, Value> = match qv.get("tax_query") {
            Some(v) if truthy(v) && is_array(v) => to_map(v),
            _ => Map::new(),
        };
        if !empty_key(qv, "taxonomy") && !empty_key(qv, "term") {
            php_append(
                &mut tax_query,
                json!({ "taxonomy": get(qv, "taxonomy"), "terms": [get(qv, "term")], "field": "slug" }),
            );
        }
        for t in rf_models::taxonomies::get_taxonomies_objects(ctx, &json!({}), "and") {
            if t.name == "post_tag" {
                continue;
            }
            if !truthy(&t.query_var) {
                continue;
            }
            let qvar = vs(&t.query_var);
            if empty_key(qv, &qvar) {
                continue;
            }
            if let Some(Value::String(s)) = qv.get(&qvar)
                && t.rewrite.get("hierarchical").is_some_and(truthy)
            {
                let b = rf_formatting::url::wp_basename(s, "");
                qv.insert(qvar.clone(), json!(b));
            }
            let term = get(qv, &qvar);
            let mut list: Vec<Value> = if is_array(&term) {
                arr(&term)
            } else {
                vs(&term)
                    .split(',')
                    .map(|x| json!(x.trim_matches([' ', '\t', '\n', '\r', '\0', '\x0B'])))
                    .collect()
            };
            php_sort(&mut list);
            let joined = list.iter().map(vs).collect::<Vec<_>>().join(",");
            if joined.contains('+') {
                for part in joined
                    .split('+')
                    .filter(|x| !x.is_empty())
                    .collect::<Vec<_>>()
                    .iter()
                {
                    php_append(
                        &mut tax_query,
                        json!({ "taxonomy": t.name, "field": "slug", "terms": [part] }),
                    );
                }
            } else {
                let terms: Vec<Value> = split_runs(&joined, |c| c == ',')
                    .into_iter()
                    .map(Value::String)
                    .collect();
                php_append(
                    &mut tax_query,
                    json!({ "taxonomy": t.name, "field": "slug", "terms": terms }),
                );
            }
        }

        if is_array(&get(qv, "cat")) {
            let s = arr(&get(qv, "cat"))
                .iter()
                .map(vs)
                .collect::<Vec<_>>()
                .join(",");
            qv.insert("cat".into(), json!(s));
        }
        if !empty_key(qv, "cat") && !is_singular {
            let decoded = rf_core::util::urldecode(&get_s(qv, "cat"));
            let mut cats: Vec<i64> = split_runs(&decoded, |c| c == ',' || c.is_whitespace())
                .iter()
                .map(|x| rf_core::php::intval(x))
                .collect();
            cats.sort();
            qv.insert(
                "cat".into(),
                json!(
                    cats.iter()
                        .map(|c| c.to_string())
                        .collect::<Vec<_>>()
                        .join(",")
                ),
            );
            let cat_in: Vec<i64> = cats.iter().copied().filter(|c| *c > 0).collect();
            let cat_not_in: Vec<i64> = cats
                .iter()
                .copied()
                .filter(|c| *c < 0)
                .map(|c| c.abs())
                .collect();
            if !cat_in.is_empty() {
                php_append(
                    &mut tax_query,
                    json!({ "taxonomy": "category", "terms": cat_in, "field": "term_id", "include_children": true }),
                );
            }
            if !cat_not_in.is_empty() {
                php_append(
                    &mut tax_query,
                    json!({ "taxonomy": "category", "terms": cat_not_in, "field": "term_id", "operator": "NOT IN", "include_children": true }),
                );
            }
        }

        if !empty_key(qv, "category__and") && arr(&get(qv, "category__and")).len() == 1 {
            let first = arr(&get(qv, "category__and"))
                .into_iter()
                .next()
                .unwrap_or(Value::Null);
            let mut cin = arr(&get(qv, "category__in"));
            cin.push(json!(absint(&first)));
            qv.insert("category__in".into(), Value::Array(cin));
            qv.shift_remove("category__and");
        }
        let absint_sorted = |v: &Value| -> Vec<Value> {
            let mut l: Vec<u64> = crate::util::array_unique(arr(v))
                .iter()
                .map(absint)
                .collect();
            l.sort();
            l.into_iter().map(|x| json!(x)).collect()
        };
        if !empty_key(qv, "category__in") {
            let l = absint_sorted(&get(qv, "category__in"));
            qv.insert("category__in".into(), Value::Array(l.clone()));
            php_append(
                &mut tax_query,
                json!({ "taxonomy": "category", "terms": l, "field": "term_id", "include_children": false }),
            );
        }
        if !empty_key(qv, "category__not_in") {
            let l = absint_sorted(&get(qv, "category__not_in"));
            qv.insert("category__not_in".into(), Value::Array(l.clone()));
            php_append(
                &mut tax_query,
                json!({ "taxonomy": "category", "terms": l, "operator": "NOT IN", "include_children": false }),
            );
        }
        if !empty_key(qv, "category__and") {
            let l = absint_sorted(&get(qv, "category__and"));
            qv.insert("category__and".into(), Value::Array(l.clone()));
            php_append(
                &mut tax_query,
                json!({ "taxonomy": "category", "terms": l, "field": "term_id", "operator": "AND", "include_children": false }),
            );
        }

        if is_array(&get(qv, "tag")) {
            let s = arr(&get(qv, "tag"))
                .iter()
                .map(vs)
                .collect::<Vec<_>>()
                .join(",");
            qv.insert("tag".into(), json!(s));
        }
        if not_empty_str(&get(qv, "tag")) && !is_singular && changed {
            let tag = get_s(qv, "tag");
            let slug = |t: &str| {
                rf_models::terms::sanitize_term_field(ctx, "slug", json!(t), 0, "post_tag", "db")
            };
            if tag.contains(',') {
                for t in preg_split_all(&tag, |c| matches!(c, ',' | '\r' | '\n' | '\t' | ' ')) {
                    let mut l = arr(&get(qv, "tag_slug__in"));
                    l.push(slug(&t));
                    php_sort(&mut l);
                    qv.insert("tag_slug__in".into(), Value::Array(l));
                }
            } else if tag.contains(['+', '\r', '\n', '\t', ' ']) || !empty_key(qv, "cat") {
                for t in preg_split_all(&tag, |c| matches!(c, '+' | '\r' | '\n' | '\t' | ' ')) {
                    let mut l = arr(&get(qv, "tag_slug__and"));
                    l.push(slug(&t));
                    qv.insert("tag_slug__and".into(), Value::Array(l));
                }
            } else {
                let s = slug(&tag);
                qv.insert("tag".into(), s.clone());
                let mut l = arr(&get(qv, "tag_slug__in"));
                l.push(s);
                php_sort(&mut l);
                qv.insert("tag_slug__in".into(), Value::Array(l));
            }
        }
        if !empty_key(qv, "tag_id") {
            let id = absint(&get(qv, "tag_id"));
            qv.insert("tag_id".into(), json!(id));
            php_append(
                &mut tax_query,
                json!({ "taxonomy": "post_tag", "terms": id }),
            );
        }
        if !empty_key(qv, "tag__in") {
            let l = absint_sorted(&get(qv, "tag__in"));
            qv.insert("tag__in".into(), Value::Array(l.clone()));
            php_append(
                &mut tax_query,
                json!({ "taxonomy": "post_tag", "terms": l }),
            );
        }
        if !empty_key(qv, "tag__not_in") {
            let l = absint_sorted(&get(qv, "tag__not_in"));
            qv.insert("tag__not_in".into(), Value::Array(l.clone()));
            php_append(
                &mut tax_query,
                json!({ "taxonomy": "post_tag", "terms": l, "operator": "NOT IN" }),
            );
        }
        if !empty_key(qv, "tag__and") {
            let l = absint_sorted(&get(qv, "tag__and"));
            qv.insert("tag__and".into(), Value::Array(l.clone()));
            php_append(
                &mut tax_query,
                json!({ "taxonomy": "post_tag", "terms": l, "operator": "AND" }),
            );
        }
        let slugs_sorted = |v: &Value| -> Vec<Value> {
            let mut l: Vec<Value> = crate::util::array_unique(arr(v))
                .iter()
                .map(|x| {
                    json!(rf_formatting::sanitize::sanitize_title_for_query(
                        ctx,
                        &vs(x)
                    ))
                })
                .collect();
            php_sort(&mut l);
            l
        };
        if !empty_key(qv, "tag_slug__in") {
            let l = slugs_sorted(&get(qv, "tag_slug__in"));
            qv.insert("tag_slug__in".into(), Value::Array(l.clone()));
            php_append(
                &mut tax_query,
                json!({ "taxonomy": "post_tag", "terms": l, "field": "slug" }),
            );
        }
        if !empty_key(qv, "tag_slug__and") {
            let l = slugs_sorted(&get(qv, "tag_slug__and"));
            qv.insert("tag_slug__and".into(), Value::Array(l.clone()));
            php_append(
                &mut tax_query,
                json!({ "taxonomy": "post_tag", "terms": l, "field": "slug", "operator": "AND" }),
            );
        }

        self.d.borrow_mut().tax_query = Some(TaxQuery::new(&Value::Object(tax_query)));
        if has_filter(ctx, "parse_tax_query") {
            // The callback sees the object through `hooked_query()`; query vars changed by it
            // are picked up by the caller from `$this->query_vars`.
            self.d.borrow_mut().query_vars = qv.clone();
            let snap = self.to_value();
            self.with_hook(ctx, || do_action(ctx, "parse_tax_query", &[snap]));
        }
    }

    /// `WP_Query::set_404()`.
    pub fn set_404(self: &Rc<Self>, ctx: &Ctx) {
        {
            let mut d = self.d.borrow_mut();
            let is_feed = d.flags.is_feed;
            Self::init_query_flags(&mut d);
            d.flags.is_404 = true;
            d.flags.is_feed = is_feed;
        }
        if has_filter(ctx, "set_404") {
            let snap = self.to_value();
            self.with_hook(ctx, || do_action(ctx, "set_404", &[snap]));
        }
    }

    /// `WP_Query::get( $query_var, $default_value )`.
    pub fn get(&self, query_var: &str, default: Value) -> Value {
        self.d
            .borrow()
            .query_vars
            .get(query_var)
            .filter(|v| !v.is_null())
            .cloned()
            .unwrap_or(default)
    }

    /// `WP_Query::get()` with the `''` default, as a string.
    pub fn get_str(&self, query_var: &str) -> String {
        vs(&self.get(query_var, json!("")))
    }

    /// `WP_Query::set( $query_var, $value )`.
    pub fn set(&self, query_var: &str, value: Value) {
        self.d
            .borrow_mut()
            .query_vars
            .insert(query_var.into(), value);
    }

    /// `WP_Query::query( $query )`.
    pub fn query(self: &Rc<Self>, ctx: &Ctx, query: &Value) -> rf_core::RfResult<PostsResult> {
        self.init();
        let parsed = to_map(&rf_core::util::wp_parse_args(query, &json!({})));
        {
            let mut d = self.d.borrow_mut();
            d.query = Some(parsed.clone());
            d.query_vars = parsed;
        }
        self.get_posts(ctx)
    }

    /// `WP_Query::is_main_query()`.
    pub fn is_main_query(&self, ctx: &Ctx) -> bool {
        crate::state::is_the_main_query(ctx, self)
    }
}

/// `preg_split( '/[set]+/', $s )` (keeps leading / trailing empty pieces like PHP).
pub(crate) fn split_runs(s: &str, is_sep: impl Fn(char) -> bool) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut in_sep = false;
    for c in s.chars() {
        if is_sep(c) {
            if !in_sep {
                out.push(std::mem::take(&mut cur));
                in_sep = true;
            }
        } else {
            in_sep = false;
            cur.push(c);
        }
    }
    out.push(cur);
    out
}

/// Same as [`split_runs`] (named for readability at call sites mirroring `preg_split`).
pub(crate) fn preg_split_all(s: &str, is_sep: impl Fn(char) -> bool) -> Vec<String> {
    split_runs(s, is_sep)
}
