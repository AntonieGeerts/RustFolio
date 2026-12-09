//! link-template.php (permalinks, archive / feed / search links, edit links, admin URL
//! helpers, canonical URL, shortlinks, privacy policy links), `get_term_link()`
//! (taxonomy.php), `get_author_posts_url()` (author-template.php) and the small
//! general-template helpers they need (`get_search_query()`, `get_default_feed()`).
//!
//! Navigation (adjacent posts, pagination, comment pagination) lives in [`crate::nav`];
//! avatars in [`crate::avatar`].

use crate::query::{current_comment, current_post, main_query};
use crate::rewrite::WpRewrite;
use crate::util::str_replace_arr;
use rf_core::hooks::{apply_filters, apply_filters_str};
use rf_core::links::{admin_url_scheme, home_url};
use rf_core::php::{to_php_string, truthy};
use rf_core::util::{add_query_arg, trailingslashit};
use rf_core::{Ctx, RfResult, Value, json};
use rf_formatting::escape::{esc_attr, esc_html, esc_url};
use rf_models::{Post, Term};

pub use crate::wp::{feed_content_type, get_default_feed};

/// A `$post` argument: `0`/`null` (the global post), an ID, or a post object.
#[derive(Clone, Copy, Debug)]
pub enum PostArg<'a> {
    /// `null` / `0`: the global `$post` ([`crate::query::current_post`]).
    Current,
    /// A post ID (`0` = the global post).
    Id(u64),
    /// A post object (a `filter = 'sample'` object is used as-is).
    Post(&'a Post),
}

impl From<u64> for PostArg<'_> {
    fn from(id: u64) -> Self {
        PostArg::Id(id)
    }
}

impl<'a> From<&'a Post> for PostArg<'a> {
    fn from(p: &'a Post) -> Self {
        PostArg::Post(p)
    }
}

/// Log a database error and continue with the type's default (the link functions return
/// `false`/empty for unavailable data like WordPress does when a query fails).
pub(crate) fn ok_or_log<T: Default>(r: RfResult<T>) -> T {
    match r {
        Ok(v) => v,
        Err(e) => {
            tracing::warn!(error = %e, "rf-rewrite: database error");
            T::default()
        }
    }
}

/// `get_post( $post )`.
pub fn resolve_post(ctx: &Ctx, post: PostArg<'_>) -> Option<Post> {
    match post {
        PostArg::Current | PostArg::Id(0) => current_post(ctx),
        PostArg::Id(id) => ok_or_log(rf_models::posts::get_post(ctx, id)),
        PostArg::Post(p) => {
            if p.filter == "sample" || p.id == 0 {
                Some(p.clone())
            } else {
                Some(p.clone())
            }
        }
    }
}

fn rw<R>(ctx: &Ctx, f: impl FnOnce(&mut WpRewrite) -> R) -> R {
    crate::state::with_wp_rewrite(ctx, f)
}

fn nonempty(s: Option<String>) -> Option<String> {
    s.filter(|s| !s.is_empty())
}

fn opt_str(ctx: &Ctx, name: &str) -> String {
    rf_core::options::get_option_str(ctx, name)
}

fn opt_int(ctx: &Ctx, name: &str) -> i64 {
    rf_core::php::intval(&opt_str(ctx, name))
}

fn post_v(p: &Post) -> Value {
    p.to_value()
}

/// `user_trailingslashit( $url, $type_of_url )`.
pub fn user_trailingslashit(ctx: &Ctx, url: &str, type_of_url: &str) -> String {
    let u = user_trailingslashit_raw(ctx, url);
    apply_filters_str(ctx, "user_trailingslashit", u, &[json!(type_of_url)])
}

/// `user_trailingslashit()` before its filter.
pub fn user_trailingslashit_raw(ctx: &Ctx, url: &str) -> String {
    let slashes = rw(ctx, |r| r.use_trailing_slashes);
    if slashes { trailingslashit(url) } else { rf_core::util::untrailingslashit(url) }
}

/// `permalink_anchor( $mode )` (returns what PHP echoes).
pub fn permalink_anchor(ctx: &Ctx, mode: &str) -> String {
    let Some(post) = current_post(ctx) else { return String::new() };
    if mode.to_lowercase() == "title" {
        let t = rf_formatting::sanitize::sanitize_title(ctx, &post.post_title, "", "save");
        format!("<a id=\"{t}-{}\"></a>", post.id)
    } else {
        format!("<a id=\"post-{}\"></a>", post.id)
    }
}

/// `wp_force_plain_post_permalink( $post, $sample )`.
pub fn wp_force_plain_post_permalink(ctx: &Ctx, post: Option<&Post>, sample: Option<bool>) -> bool {
    let Some(post) = post else { return true };
    let sample = sample.unwrap_or(post.filter == "sample");
    let status = ok_or_log(rf_models::posts::get_post_status_of(ctx, post));
    let Some(so) = rf_models::post_types::get_post_status_object(ctx, &status) else { return true };
    if rf_models::post_types::get_post_type_object(ctx, &post.post_type).is_none() {
        return true;
    }
    if rf_models::post_types::is_post_status_viewable(ctx, &status)
        || (so.private && rf_models::capabilities::current_user_can(ctx, "read_post", &[json!(post.id)]))
        || (so.protected && sample)
    {
        return false;
    }
    true
}

/// `the_permalink( $post )` (returns what PHP echoes).
pub fn the_permalink(ctx: &Ctx, post: PostArg<'_>) -> String {
    let link = get_permalink(ctx, post, false).map(Value::String).unwrap_or(Value::Bool(false));
    let arg = match post {
        PostArg::Post(p) => post_v(p),
        PostArg::Id(id) => json!(id),
        PostArg::Current => json!(0),
    };
    let v = apply_filters(ctx, "the_permalink", link, &[arg]);
    esc_url(ctx, &to_php_string(&v))
}

/// `get_the_permalink( $post, $leavename )`.
pub fn get_the_permalink(ctx: &Ctx, post: PostArg<'_>, leavename: bool) -> Option<String> {
    get_permalink(ctx, post, leavename)
}

/// `wp_list_sort( $terms, array( 'term_id' => 'ASC' ) )`.
fn sort_terms_by_id(mut terms: Vec<Term>) -> Vec<Term> {
    terms.sort_by_key(|t| t.term_id);
    terms
}

/// `get_category_parents( $id, false, '/', true )` via `get_term_parents_list()`.
pub fn get_category_parents_slugs(ctx: &Ctx, id: u64, separator: &str) -> String {
    let Some(term) = ok_or_log(rf_models::terms::get_term(ctx, id, "category")) else { return String::new() };
    let mut ids = ok_or_log(rf_models::terms::get_ancestors(ctx, term.term_id, "category", "taxonomy"));
    ids.insert(0, term.term_id);
    let mut out = String::new();
    for tid in ids.iter().rev() {
        if let Some(t) = ok_or_log(rf_models::terms::get_term(ctx, *tid, "category")) {
            out.push_str(&t.slug);
            out.push_str(separator);
        }
    }
    out
}

/// `get_permalink( $post, $leavename )` (`false` → `None`).
pub fn get_permalink(ctx: &Ctx, post: PostArg<'_>, leavename: bool) -> Option<String> {
    let post = resolve_post(ctx, post)?;
    get_permalink_of(ctx, &post, leavename)
}

/// `get_permalink( WP_Post $post, $leavename )`.
pub fn get_permalink_of(ctx: &Ctx, post: &Post, leavename: bool) -> Option<String> {
    if post.id == 0 {
        return None;
    }
    let sample = post.filter == "sample";
    if post.post_type == "page" {
        return Some(get_page_link(ctx, PostArg::Post(post), leavename, sample));
    } else if post.post_type == "attachment" {
        return Some(get_attachment_link(ctx, PostArg::Post(post), leavename));
    } else if rf_models::post_types::get_post_types(ctx, &json!({"_builtin": false}), "and").contains(&post.post_type) {
        return get_post_permalink(ctx, PostArg::Post(post), leavename, sample);
    }
    let rewritecode = [
        "%year%",
        "%monthnum%",
        "%day%",
        "%hour%",
        "%minute%",
        "%second%",
        if leavename { "" } else { "%postname%" },
        "%post_id%",
        "%category%",
        "%author%",
        if leavename { "" } else { "%pagename%" },
    ];
    let permalink = opt_str(ctx, "permalink_structure");
    let permalink = apply_filters(ctx, "pre_post_link", json!(permalink), &[post_v(post), json!(leavename)]);
    let permalink_s = to_php_string(&permalink);
    let out = if truthy(&permalink) && !wp_force_plain_post_permalink(ctx, Some(post), None) {
        let mut category = String::new();
        if permalink_s.contains("%category%") {
            let cats = sort_terms_by_id(ok_or_log(rf_models::terms::get_the_category(ctx, post.id)));
            if let Some(first) = cats.first() {
                let cats_v: Vec<Value> = cats.iter().map(rf_models::terms::term_to_value).collect();
                let co = apply_filters(
                    ctx,
                    "post_link_category",
                    rf_models::terms::term_to_value(first),
                    &[Value::Array(cats_v), post_v(post)],
                );
                let co_id = match &co {
                    Value::Object(m) => m.get("term_id").map(rf_core::php::value_intval).unwrap_or(0),
                    v => rf_core::php::value_intval(v),
                } as u64;
                if let Some(t) = ok_or_log(rf_models::terms::get_term(ctx, co_id, "category")) {
                    category = t.slug.clone();
                    if t.parent > 0 {
                        category = get_category_parents_slugs(ctx, t.parent, "/") + &category;
                    }
                }
            }
            // Show the default category in permalinks without assigning it explicitly.
            if category.is_empty() {
                let dc = opt_int(ctx, "default_category").max(0) as u64;
                if let Some(t) = ok_or_log(rf_models::terms::get_term(ctx, dc, "category")) {
                    category = t.slug;
                }
            }
        }
        let mut author = String::new();
        if permalink_s.contains("%author%")
            && let Some(u) = ok_or_log(rf_models::users::get_userdata(ctx, post.post_author)) {
                author = u.user_nicename;
            }
        let date_s = post.post_date.replace(['-', ':'], " ");
        let date: Vec<&str> = date_s.split(' ').collect();
        let d = |i: usize| date.get(i).copied().unwrap_or("").to_string();
        let rewritereplace = [
            d(0),
            d(1),
            d(2),
            d(3),
            d(4),
            d(5),
            post.post_name.clone(),
            post.id.to_string(),
            category,
            author,
            post.post_name.clone(),
        ];
        let p = home_url(ctx, &str_replace_arr(&permalink_s, &rewritecode.map(String::from), &rewritereplace));
        user_trailingslashit(ctx, &p, "single")
    } else {
        home_url(ctx, &format!("?p={}", post.id))
    };
    Some(apply_filters_str(ctx, "post_link", out, &[post_v(post), json!(leavename)]))
}

/// `get_post_permalink( $post, $leavename, $sample )`.
pub fn get_post_permalink(ctx: &Ctx, post: PostArg<'_>, leavename: bool, sample: bool) -> Option<String> {
    let post = resolve_post(ctx, post)?;
    let post_link = rw(ctx, |r| r.get_extra_permastruct(&post.post_type));
    let mut slug = post.post_name.clone();
    let force_plain = wp_force_plain_post_permalink(ctx, Some(&post), None);
    let pto = rf_models::post_types::get_post_type_object(ctx, &post.post_type);
    if pto.is_some_and(|p| p.hierarchical) {
        slug = ok_or_log(rf_models::posts::get_page_uri(ctx, post.id)).unwrap_or_default();
    }
    let link = match nonempty(post_link) {
        Some(mut pl) if !force_plain || sample => {
            if !leavename {
                pl = pl.replace(&format!("%{}%", post.post_type), &slug);
            }
            home_url(ctx, &user_trailingslashit(ctx, &pl, ""))
        }
        _ => {
            let qv = pto.map(|p| p.query_var.clone()).unwrap_or(Value::Bool(false));
            let l = if truthy(&qv) && !force_plain {
                add_query_arg(&[(&to_php_string(&qv), Some(slug.as_str()))], "")
            } else {
                let id = post.id.to_string();
                add_query_arg(&[("post_type", Some(post.post_type.as_str())), ("p", Some(id.as_str()))], "")
            };
            home_url(ctx, &l)
        }
    };
    Some(apply_filters_str(ctx, "post_type_link", link, &[post_v(&post), json!(leavename), json!(sample)]))
}

/// `get_page_link( $post, $leavename, $sample )`.
pub fn get_page_link(ctx: &Ctx, post: PostArg<'_>, leavename: bool, sample: bool) -> String {
    let Some(post) = resolve_post(ctx, post) else { return String::new() };
    let link = if opt_str(ctx, "show_on_front") == "page" && opt_int(ctx, "page_on_front") == post.id as i64 {
        home_url(ctx, "/")
    } else {
        _get_page_link(ctx, PostArg::Post(&post), leavename, sample)
    };
    apply_filters_str(ctx, "page_link", link, &[json!(post.id), json!(sample)])
}

/// `_get_page_link( $post, $leavename, $sample )`.
pub fn _get_page_link(ctx: &Ctx, post: PostArg<'_>, leavename: bool, sample: bool) -> String {
    let Some(post) = resolve_post(ctx, post) else { return String::new() };
    let force_plain = wp_force_plain_post_permalink(ctx, Some(&post), None);
    let link = rw(ctx, |r| r.get_page_permastruct());
    let link = match nonempty(link) {
        Some(mut l) if !force_plain || sample => {
            if !leavename {
                let uri = ok_or_log(rf_models::posts::get_page_uri(ctx, post.id)).unwrap_or_default();
                l = l.replace("%pagename%", &uri);
            }
            let l = home_url(ctx, &l);
            user_trailingslashit(ctx, &l, "page")
        }
        _ => home_url(ctx, &format!("?page_id={}", post.id)),
    };
    apply_filters_str(ctx, "_get_page_link", link, &[json!(post.id)])
}

/// `get_attachment_link( $post, $leavename )`.
pub fn get_attachment_link(ctx: &Ctx, post: PostArg<'_>, leavename: bool) -> String {
    let Some(post) = resolve_post(ctx, post) else { return String::new() };
    let force_plain = wp_force_plain_post_permalink(ctx, Some(&post), None);
    let parent_id = post.post_parent;
    let parent = if parent_id > 0 { ok_or_log(rf_models::posts::get_post(ctx, parent_id)) } else { None };
    let mut parent_valid = true;
    if parent_id > 0
        && (parent_id == post.id
            || parent.is_none()
            || !parent.as_ref().is_some_and(|p| rf_models::post_types::is_post_type_viewable(ctx, &p.post_type)))
    {
        parent_valid = false;
    }
    let using = rw(ctx, |r| r.using_permalinks());
    let mut link: Option<String> = None;
    if force_plain || !parent_valid {
        link = None;
    } else if using && parent.is_some() {
        let parent = parent.unwrap();
        let parentlink = if parent.post_type == "page" {
            _get_page_link(ctx, PostArg::Id(post.post_parent), false, false)
        } else {
            get_permalink(ctx, PostArg::Id(post.post_parent), false).unwrap_or_default()
        };
        let name = if rf_core::php::is_numeric(&post.post_name) || opt_str(ctx, "permalink_structure").contains("%category%")
        {
            format!("attachment/{}", post.post_name)
        } else {
            post.post_name.clone()
        };
        if !parentlink.contains('?') {
            link = Some(user_trailingslashit(ctx, &(trailingslashit(&parentlink) + "%postname%"), ""));
        }
        if !leavename {
            link = link.map(|l| l.replace("%postname%", &name));
        }
    } else if using && !leavename {
        link = Some(home_url(ctx, &user_trailingslashit(ctx, &post.post_name, "")));
    }
    let link = match link.filter(|l| !l.is_empty()) {
        Some(l) => l,
        None => home_url(ctx, &format!("/?attachment_id={}", post.id)),
    };
    apply_filters_str(ctx, "attachment_link", link, &[json!(post.id)])
}

fn ct(ctx: &Ctx, kind: &str) -> String {
    rf_l10n::current_time(ctx, kind, false)
}

/// `get_year_link( $year )` (`0` = the current year).
pub fn get_year_link(ctx: &Ctx, year: i64) -> String {
    let year_s = if year == 0 { ct(ctx, "Y") } else { year.to_string() };
    let link = year_link_raw(ctx, &year_s);
    apply_filters_str(ctx, "year_link", link, &[json!(year_s)])
}

/// `get_year_link()` before its `year_link` filter.
pub fn year_link_raw(ctx: &Ctx, year_s: &str) -> String {
    match nonempty(rw(ctx, |r| r.get_year_permastruct())) {
        Some(l) => home_url(ctx, &user_trailingslashit(ctx, &l.replace("%year%", year_s), "year")),
        None => home_url(ctx, &format!("?m={year_s}")),
    }
}

/// `get_month_link( $year, $month )` (`0` = current).
pub fn get_month_link(ctx: &Ctx, year: i64, month: i64) -> String {
    let year_s = if year == 0 { ct(ctx, "Y") } else { year.to_string() };
    let month_s = if month == 0 { ct(ctx, "m") } else { month.to_string() };
    let link = month_link_raw(ctx, &year_s, &month_s);
    apply_filters_str(ctx, "month_link", link, &[json!(year_s), json!(month_s)])
}

/// `get_month_link()` before its `month_link` filter.
pub fn month_link_raw(ctx: &Ctx, year_s: &str, month_s: &str) -> String {
    let m2 = crate::util::zeroise(&rf_core::php::intval(month_s).to_string(), 2);
    match nonempty(rw(ctx, |r| r.get_month_permastruct())) {
        Some(l) => {
            let l = l.replace("%year%", year_s).replace("%monthnum%", &m2);
            home_url(ctx, &user_trailingslashit(ctx, &l, "month"))
        }
        None => home_url(ctx, &format!("?m={year_s}{}", crate::util::zeroise(month_s, 2))),
    }
}

/// `get_day_link( $year, $month, $day )` (`0` = current).
pub fn get_day_link(ctx: &Ctx, year: i64, month: i64, day: i64) -> String {
    let year_s = if year == 0 { ct(ctx, "Y") } else { year.to_string() };
    let month_s = if month == 0 { ct(ctx, "m") } else { month.to_string() };
    let day_s = if day == 0 { ct(ctx, "j") } else { day.to_string() };
    let link = day_link_raw(ctx, &year_s, &month_s, &day_s);
    apply_filters_str(ctx, "day_link", link, &[json!(year_s), json!(month_s), json!(day_s)])
}

/// `get_day_link()` before its `day_link` filter.
pub fn day_link_raw(ctx: &Ctx, year_s: &str, month_s: &str, day_s: &str) -> String {
    match nonempty(rw(ctx, |r| r.get_day_permastruct())) {
        Some(l) => {
            let l = l
                .replace("%year%", year_s)
                .replace("%monthnum%", &crate::util::zeroise(&rf_core::php::intval(month_s).to_string(), 2))
                .replace("%day%", &crate::util::zeroise(&rf_core::php::intval(day_s).to_string(), 2));
            home_url(ctx, &user_trailingslashit(ctx, &l, "day"))
        }
        None => home_url(
            ctx,
            &format!("?m={year_s}{}{}", crate::util::zeroise(month_s, 2), crate::util::zeroise(day_s, 2)),
        ),
    }
}

/// `the_feed_link( $anchor, $feed )` (returns what PHP echoes).
pub fn the_feed_link(ctx: &Ctx, anchor: &str, feed: &str) -> String {
    let link = format!("<a href=\"{}\">{anchor}</a>", esc_url(ctx, &get_feed_link(ctx, feed)));
    apply_filters_str(ctx, "the_feed_link", link, &[json!(feed)])
}

/// `get_feed_link( $feed )`.
pub fn get_feed_link(ctx: &Ctx, feed: &str) -> String {
    let mut feed = feed.to_string();
    let permalink = nonempty(rw(ctx, |r| r.get_feed_permastruct()));
    let output = if let Some(mut permalink) = permalink {
        if feed.contains("comments_") {
            feed = feed.replace("comments_", "");
            permalink = rw(ctx, |r| r.get_comment_feed_permastruct()).unwrap_or_default();
        }
        if get_default_feed(ctx) == feed {
            feed = String::new();
        }
        let p = permalink.replace("%feed%", &feed);
        let p = crate::preg::preg_replace("/+", "/", &format!("/{p}"));
        home_url(ctx, &user_trailingslashit(ctx, &p, "feed"))
    } else {
        if feed.is_empty() {
            feed = get_default_feed(ctx);
        }
        if feed.contains("comments_") {
            feed = feed.replace("comments_", "comments-");
        }
        home_url(ctx, &format!("?feed={feed}"))
    };
    apply_filters_str(ctx, "feed_link", output, &[json!(feed)])
}

/// `get_post_comments_feed_link( $post_id, $feed )`.
pub fn get_post_comments_feed_link(ctx: &Ctx, post_id: u64, feed: &str) -> String {
    let post_id = if post_id == 0 { crate::query::get_the_id(ctx) } else { post_id };
    let feed = if feed.is_empty() { get_default_feed(ctx) } else { feed.to_string() };
    let Some(post) = ok_or_log(rf_models::posts::get_post(ctx, post_id)) else { return String::new() };
    let unattached = post.post_type == "attachment" && post.post_parent == 0;
    let default_feed = get_default_feed(ctx);
    let pid = post_id.to_string();
    let url = if truthy(&json!(opt_str(ctx, "permalink_structure"))) {
        let url = if opt_str(ctx, "show_on_front") == "page" && opt_int(ctx, "page_on_front") == post_id as i64 {
            _get_page_link(ctx, PostArg::Id(post_id), false, false)
        } else {
            get_permalink(ctx, PostArg::Id(post_id), false).unwrap_or_default()
        };
        if unattached {
            let mut url = home_url(ctx, "/feed/");
            if default_feed != feed {
                url.push_str(&format!("{feed}/"));
            }
            add_query_arg(&[("attachment_id", Some(pid.as_str()))], &url)
        } else {
            let mut url = trailingslashit(&url) + "feed";
            if default_feed != feed {
                url.push_str(&format!("/{feed}"));
            }
            user_trailingslashit(ctx, &url, "single_feed")
        }
    } else {
        let key = if unattached {
            "attachment_id"
        } else if post.post_type == "page" {
            "page_id"
        } else {
            "p"
        };
        add_query_arg(&[("feed", Some(feed.as_str())), (key, Some(pid.as_str()))], &home_url(ctx, "/"))
    };
    apply_filters_str(ctx, "post_comments_feed_link", url, &[])
}

/// `post_comments_feed_link( $link_text, $post_id, $feed )` (returns what PHP echoes).
pub fn post_comments_feed_link(ctx: &Ctx, link_text: &str, post_id: u64, feed: &str) -> String {
    let url = get_post_comments_feed_link(ctx, post_id, feed);
    let text = if link_text.is_empty() { rf_l10n::__(ctx, "Comments Feed", "default") } else { link_text.to_string() };
    let link = format!("<a href=\"{}\">{text}</a>", esc_url(ctx, &url));
    apply_filters_str(ctx, "post_comments_feed_link_html", link, &[json!(post_id), json!(feed)])
}

/// `get_author_feed_link( $author_id, $feed )`.
pub fn get_author_feed_link(ctx: &Ctx, author_id: i64, feed: &str) -> String {
    let feed = if feed.is_empty() { get_default_feed(ctx) } else { feed.to_string() };
    let link = author_feed_link_raw(ctx, author_id, &feed);
    apply_filters_str(ctx, "author_feed_link", link, &[json!(feed)])
}

/// `get_author_feed_link()` before its `author_feed_link` filter (`feed` not empty).
pub fn author_feed_link_raw(ctx: &Ctx, author_id: i64, feed: &str) -> String {
    if opt_str(ctx, "permalink_structure").is_empty() {
        home_url(ctx, &format!("?feed={feed}&amp;author={author_id}"))
    } else {
        let link = get_author_posts_url(ctx, author_id, "");
        let fl = if get_default_feed(ctx) == feed { "feed".to_string() } else { format!("feed/{feed}") };
        trailingslashit(&link) + &user_trailingslashit(ctx, &fl, "feed")
    }
}

/// A term argument: an ID (`get_term()`), a slug (`get_term_by( 'slug' )`), or an object.
#[derive(Clone, Copy, Debug)]
pub enum TermArg<'a> {
    Id(u64),
    Slug(&'a str),
    Term(&'a Term),
}

fn resolve_term(ctx: &Ctx, term: TermArg<'_>, taxonomy: &str) -> Option<Term> {
    match term {
        TermArg::Id(id) => ok_or_log(rf_models::terms::get_term(ctx, id, taxonomy)),
        TermArg::Slug(s) => ok_or_log(rf_models::terms::get_term_by(ctx, "slug", &json!(s), taxonomy)),
        TermArg::Term(t) => Some(t.clone()),
    }
}

/// `get_category_feed_link( $cat, $feed )`.
pub fn get_category_feed_link(ctx: &Ctx, cat: u64, feed: &str) -> Option<String> {
    get_term_feed_link(ctx, TermArg::Id(cat), "category", feed)
}

/// `get_term_feed_link( $term, $taxonomy, $feed )`.
pub fn get_term_feed_link(ctx: &Ctx, term: TermArg<'_>, taxonomy: &str, feed: &str) -> Option<String> {
    let term = match term {
        TermArg::Slug(s) => resolve_term(ctx, TermArg::Id(rf_core::php::intval(s).max(0) as u64), taxonomy),
        t => resolve_term(ctx, t, taxonomy),
    }?;
    let taxonomy = term.taxonomy.clone();
    let feed = if feed.is_empty() { get_default_feed(ctx) } else { feed.to_string() };
    let link = term_feed_link_raw(ctx, &term, &feed);
    Some(if taxonomy == "category" {
        apply_filters_str(ctx, "category_feed_link", link, &[json!(feed)])
    } else if taxonomy == "post_tag" {
        apply_filters_str(ctx, "tag_feed_link", link, &[json!(feed)])
    } else {
        apply_filters_str(ctx, "taxonomy_feed_link", link, &[json!(feed), json!(taxonomy)])
    })
}

/// `get_term_feed_link()` before its `*_feed_link` filters (`feed` not empty).
pub fn term_feed_link_raw(ctx: &Ctx, term: &Term, feed: &str) -> String {
    let taxonomy = term.taxonomy.clone();
    if opt_str(ctx, "permalink_structure").is_empty() {
        if taxonomy == "category" {
            home_url(ctx, &format!("?feed={feed}&amp;cat={}", term.term_id))
        } else if taxonomy == "post_tag" {
            home_url(ctx, &format!("?feed={feed}&amp;tag={}", term.slug))
        } else {
            let qv = rf_models::taxonomies::get_taxonomy(ctx, &taxonomy).map(|t| to_php_string(&t.query_var)).unwrap_or_default();
            home_url(ctx, &format!("?feed={feed}&amp;{qv}={}", term.slug))
        }
    } else {
        let link = get_term_link(ctx, TermArg::Term(term), &taxonomy).unwrap_or_default();
        let fl = if get_default_feed(ctx) == feed { "feed".to_string() } else { format!("feed/{feed}") };
        trailingslashit(&link) + &user_trailingslashit(ctx, &fl, "feed")
    }
}

/// `get_tag_feed_link( $tag, $feed )`.
pub fn get_tag_feed_link(ctx: &Ctx, tag: u64, feed: &str) -> Option<String> {
    get_term_feed_link(ctx, TermArg::Id(tag), "post_tag", feed)
}

/// `get_term_link( $term, $taxonomy )` (`WP_Error` → `None`).
pub fn get_term_link(ctx: &Ctx, term: TermArg<'_>, taxonomy: &str) -> Option<String> {
    let term = resolve_term(ctx, term, taxonomy)?;
    let taxonomy = term.taxonomy.clone();
    let mut termlink = term_link_raw(ctx, &term);
    if taxonomy == "post_tag" {
        termlink = apply_filters_str(ctx, "tag_link", termlink, &[json!(term.term_id)]);
    } else if taxonomy == "category" {
        termlink = apply_filters_str(ctx, "category_link", termlink, &[json!(term.term_id)]);
    }
    Some(apply_filters_str(ctx, "term_link", termlink, &[rf_models::terms::term_to_value(&term), json!(taxonomy)]))
}

/// `get_term_link()` before its `tag_link` / `category_link` / `term_link` filters
/// (`pre_term_link` is applied).
pub fn term_link_raw(ctx: &Ctx, term: &Term) -> String {
    let taxonomy = term.taxonomy.clone();
    let termlink = rw(ctx, |r| r.get_extra_permastruct(&taxonomy));
    let tl = apply_filters(
        ctx,
        "pre_term_link",
        termlink.map(Value::String).unwrap_or(Value::Bool(false)),
        &[rf_models::terms::term_to_value(term)],
    );
    let slug = term.slug.clone();
    let t = rf_models::taxonomies::get_taxonomy(ctx, &taxonomy);
    if !truthy(&tl) {
        let l = if taxonomy == "category" {
            format!("?cat={}", term.term_id)
        } else if let Some(qv) = t.as_ref().map(|t| t.query_var.clone()).filter(truthy) {
            format!("?{}={slug}", to_php_string(&qv))
        } else {
            format!("?taxonomy={taxonomy}&term={slug}")
        };
        home_url(ctx, &l)
    } else {
        let mut l = to_php_string(&tl);
        let hier = t.as_ref().and_then(|t| t.rewrite.get("hierarchical").cloned()).is_some_and(|v| truthy(&v));
        if hier {
            let ancestors = ok_or_log(rf_models::terms::get_ancestors(ctx, term.term_id, &taxonomy, "taxonomy"));
            let mut slugs: Vec<String> = ancestors
                .iter()
                .map(|a| ok_or_log(rf_models::terms::get_term(ctx, *a, &taxonomy)).map(|t| t.slug).unwrap_or_default())
                .collect();
            slugs.reverse();
            slugs.push(slug.clone());
            l = l.replace(&format!("%{taxonomy}%"), &slugs.join("/"));
        } else {
            l = l.replace(&format!("%{taxonomy}%"), &slug);
        }
        home_url(ctx, &user_trailingslashit(ctx, &l, "category"))
    }
}

/// `get_category_link( $category )`.
pub fn get_category_link(ctx: &Ctx, category: u64) -> String {
    get_term_link(ctx, TermArg::Id(category), "category").unwrap_or_default()
}

/// `get_tag_link( $tag )`.
pub fn get_tag_link(ctx: &Ctx, tag: u64) -> String {
    get_term_link(ctx, TermArg::Id(tag), "post_tag").unwrap_or_default()
}

/// `get_author_posts_url( $author_id, $author_nicename )`.
pub fn get_author_posts_url(ctx: &Ctx, author_id: i64, author_nicename: &str) -> String {
    let mut nicename = author_nicename.to_string();
    let using = nonempty(rw(ctx, |r| r.get_author_permastruct())).is_some();
    if using && nicename.is_empty() && author_id > 0
        && let Some(u) = ok_or_log(rf_models::users::get_userdata(ctx, author_id as u64)) {
            nicename = u.user_nicename;
        }
    let link = author_posts_url_raw(ctx, author_id, &nicename);
    apply_filters_str(ctx, "author_link", link, &[json!(author_id), json!(nicename)])
}

/// `get_author_posts_url()` before its `author_link` filter (the nicename already resolved).
pub fn author_posts_url_raw(ctx: &Ctx, author_id: i64, author_nicename: &str) -> String {
    match nonempty(rw(ctx, |r| r.get_author_permastruct())) {
        None => format!("{}?author={author_id}", home_url(ctx, "/")),
        Some(l) => home_url(ctx, &user_trailingslashit(ctx, &l.replace("%author%", author_nicename), "")),
    }
}

/// `get_edit_tag_link( $tag, $taxonomy )`.
pub fn get_edit_tag_link(ctx: &Ctx, tag: u64, taxonomy: &str) -> Value {
    let l = get_edit_term_link(ctx, tag, taxonomy, "").map(Value::String).unwrap_or(Value::Null);
    apply_filters(ctx, "get_edit_tag_link", l, &[])
}

/// `edit_tag_link( $link, $before, $after, $tag )` (returns what PHP echoes).
pub fn edit_tag_link(ctx: &Ctx, link: &str, before: &str, after: &str, tag: Option<u64>) -> String {
    let l = edit_term_link(ctx, link, "", "", tag).unwrap_or_default();
    format!("{before}{}{after}", apply_filters_str(ctx, "edit_tag_link", l, &[]))
}

/// `get_edit_term_link( $term, $taxonomy, $object_type )` (`null` → `None`).
pub fn get_edit_term_link(ctx: &Ctx, term: u64, taxonomy: &str, object_type: &str) -> Option<String> {
    let term = ok_or_log(rf_models::terms::get_term(ctx, term, taxonomy))?;
    let tax = rf_models::taxonomies::get_taxonomy(ctx, &term.taxonomy)?;
    let term_id = term.term_id;
    if !rf_models::capabilities::current_user_can(ctx, "edit_term", &[json!(term_id)]) {
        return None;
    }
    let tid = term_id.to_string();
    let mut args: Vec<(&str, Option<&str>)> = vec![("taxonomy", Some(tax.name.as_str())), ("tag_ID", Some(tid.as_str()))];
    let first_ot = tax.object_type.first().cloned();
    if !object_type.is_empty() {
        args.push(("post_type", Some(object_type)));
    } else if let Some(ot) = first_ot.as_deref() {
        args.push(("post_type", Some(ot)));
    }
    let location = if tax.show_ui { add_query_arg(&args, &rf_core::links::admin_url(ctx, "term.php")) } else { String::new() };
    Some(apply_filters_str(
        ctx,
        "get_edit_term_link",
        location,
        &[json!(term_id), json!(taxonomy), json!(object_type)],
    ))
}

/// `edit_term_link( $link, $before, $after, $term, false )` (`None` = the queried term).
pub fn edit_term_link(ctx: &Ctx, link: &str, before: &str, after: &str, term: Option<u64>) -> Option<String> {
    let term = match term {
        Some(id) => ok_or_log(rf_models::terms::get_term(ctx, id, "")),
        None => match main_query(ctx).queried_object() {
            crate::query::QueriedObject::Term(t) => Some(t),
            _ => None,
        },
    }?;
    if !rf_models::capabilities::current_user_can(ctx, "edit_term", &[json!(term.term_id)]) {
        return None;
    }
    let text = if link.is_empty() { rf_l10n::__(ctx, "Edit This", "default") } else { link.to_string() };
    let href = get_edit_term_link(ctx, term.term_id, &term.taxonomy, "").unwrap_or_default();
    let l = format!("<a href=\"{href}\">{text}</a>");
    Some(format!("{before}{}{after}", apply_filters_str(ctx, "edit_term_link", l, &[json!(term.term_id)])))
}

/// `get_search_query( $escaped )`.
pub fn get_search_query(ctx: &Ctx, escaped: bool) -> String {
    let q = apply_filters(ctx, "get_search_query", crate::query::get_query_var(ctx, "s"), &[]);
    let q = to_php_string(&q);
    if escaped { esc_attr(ctx, &q) } else { q }
}

/// `get_search_link( $query )`.
pub fn get_search_link(ctx: &Ctx, query: &str) -> String {
    let search = if query.is_empty() { get_search_query(ctx, false) } else { crate::util::stripslashes(query) };
    let (link, search) = match nonempty(rw(ctx, |r| r.get_search_permastruct())) {
        None => (home_url(ctx, &format!("?s={}", rf_core::util::urlencode(&search))), search),
        Some(p) => {
            let s = rf_core::util::urlencode(&search).replace("%2F", "/");
            let l = p.replace("%search%", &s);
            (home_url(ctx, &user_trailingslashit(ctx, &l, "search")), s)
        }
    };
    apply_filters_str(ctx, "search_link", link, &[json!(search)])
}

/// `get_search_feed_link( $search_query, $feed )`.
pub fn get_search_feed_link(ctx: &Ctx, search_query: &str, feed: &str) -> String {
    let link = get_search_link(ctx, search_query);
    let feed = if feed.is_empty() { get_default_feed(ctx) } else { feed.to_string() };
    let link = match nonempty(rw(ctx, |r| r.get_search_permastruct())) {
        None => add_query_arg(&[("feed", Some(feed.as_str()))], &link),
        Some(_) => trailingslashit(&link) + &format!("feed/{feed}/"),
    };
    apply_filters_str(ctx, "search_feed_link", link, &[json!(feed), json!("posts")])
}

/// `get_search_comments_feed_link( $search_query, $feed )`.
pub fn get_search_comments_feed_link(ctx: &Ctx, search_query: &str, feed: &str) -> String {
    let feed = if feed.is_empty() { get_default_feed(ctx) } else { feed.to_string() };
    let link = get_search_feed_link(ctx, search_query, &feed);
    let link = match nonempty(rw(ctx, |r| r.get_search_permastruct())) {
        None => add_query_arg(&[("feed", Some(&format!("comments-{feed}")))], &link),
        Some(_) => add_query_arg(&[("withcomments", Some("1"))], &link),
    };
    apply_filters_str(ctx, "search_feed_link", link, &[json!(feed), json!("comments")])
}

/// `get_post_type_archive_link( $post_type )`.
pub fn get_post_type_archive_link(ctx: &Ctx, post_type: &str) -> Option<String> {
    let pto = rf_models::post_types::get_post_type_object(ctx, post_type)?;
    if post_type == "post" {
        let pfp = opt_int(ctx, "page_for_posts");
        let link = if opt_str(ctx, "show_on_front") == "page" && pfp > 0 {
            get_permalink(ctx, PostArg::Id(pfp as u64), false).map(Value::String).unwrap_or(Value::Bool(false))
        } else {
            json!(home_url(ctx, ""))
        };
        let v = apply_filters(ctx, "post_type_archive_link", link, &[json!(post_type)]);
        return if truthy(&v) { Some(to_php_string(&v)) } else { None };
    }
    if !truthy(&pto.has_archive) {
        return None;
    }
    let link = post_type_archive_link_raw(ctx, pto);
    let v = apply_filters(ctx, "post_type_archive_link", json!(link), &[json!(post_type)]);
    if truthy(&v) { Some(to_php_string(&v)) } else { None }
}

/// `get_post_type_archive_link()` of a type with `has_archive` (not `post`), before the
/// `post_type_archive_link` filter.
pub fn post_type_archive_link_raw(ctx: &Ctx, pto: &rf_models::PostType) -> String {
    let post_type = pto.name.as_str();
    match &pto.rewrite {
        Value::Object(rw_args) if !opt_str(ctx, "permalink_structure").is_empty() => {
            let s = if pto.has_archive == Value::Bool(true) {
                rw_args.get("slug").map(to_php_string).unwrap_or_default()
            } else {
                to_php_string(&pto.has_archive)
            };
            let (front, root) = rw(ctx, |r| (r.front.clone(), r.root.clone()));
            let s = if rw_args.get("with_front").is_some_and(truthy) { front + &s } else { root + &s };
            home_url(ctx, &user_trailingslashit(ctx, &s, "post_type_archive"))
        }
        _ => home_url(ctx, &format!("?post_type={post_type}")),
    }
}

/// `get_post_type_archive_feed_link( $post_type, $feed )`.
pub fn get_post_type_archive_feed_link(ctx: &Ctx, post_type: &str, feed: &str) -> Option<String> {
    let default_feed = get_default_feed(ctx);
    let feed = if feed.is_empty() { default_feed.clone() } else { feed.to_string() };
    let link = get_post_type_archive_link(ctx, post_type)?;
    let pto = rf_models::post_types::get_post_type_object(ctx, post_type)?;
    let feeds = matches!(&pto.rewrite, Value::Object(m) if m.get("feeds").is_some_and(truthy));
    let link = if !opt_str(ctx, "permalink_structure").is_empty() && feeds {
        let mut l = trailingslashit(&link) + "feed/";
        if feed != default_feed {
            l.push_str(&format!("{feed}/"));
        }
        l
    } else {
        add_query_arg(&[("feed", Some(feed.as_str()))], &link)
    };
    Some(apply_filters_str(ctx, "post_type_archive_feed_link", link, &[json!(feed)]))
}

/// `get_preview_post_link( $post, $query_args, $preview_link )`.
pub fn get_preview_post_link(
    ctx: &Ctx,
    post: PostArg<'_>,
    query_args: &[(&str, &str)],
    preview_link: &str,
) -> Option<String> {
    let post = resolve_post(ctx, post)?;
    let preview = preview_post_link_raw(ctx, &post, query_args, preview_link);
    Some(apply_filters_str(ctx, "preview_post_link", preview, &[post_v(&post)]))
}

/// `get_preview_post_link()` before its `preview_post_link` filter.
pub fn preview_post_link_raw(ctx: &Ctx, post: &Post, query_args: &[(&str, &str)], preview_link: &str) -> String {
    let mut preview = preview_link.to_string();
    let viewable = rf_models::post_types::get_post_type_object(ctx, &post.post_type)
        .is_some_and(|p| rf_models::post_types::is_post_type_object_viewable(ctx, p));
    if viewable {
        if preview.is_empty() {
            preview = rf_core::links::set_url_scheme(ctx, &get_permalink_of(ctx, post, false).unwrap_or_default(), None);
        }
        let mut args: Vec<(&str, Option<&str>)> = query_args.iter().map(|(k, v)| (*k, Some(*v))).collect();
        args.retain(|(k, _)| *k != "preview");
        args.push(("preview", Some("true")));
        preview = add_query_arg(&args, &preview);
    }
    preview
}

/// PHP `sprintf()` for the `_edit_link` formats (`%s`, `%d`, `%1$s` ...).
fn sprintf_edit(fmt: &str, args: &[String]) -> String {
    let mut out = String::new();
    let mut it = fmt.chars().peekable();
    let mut next = 0usize;
    while let Some(c) = it.next() {
        if c != '%' {
            out.push(c);
            continue;
        }
        let mut spec = String::new();
        while let Some(&d) = it.peek() {
            spec.push(d);
            it.next();
            if d.is_ascii_alphabetic() || d == '%' {
                break;
            }
        }
        if spec == "%" {
            out.push('%');
            continue;
        }
        let conv = spec.chars().last().unwrap_or('s');
        let idx = match spec.find('$') {
            Some(p) => spec[..p].parse::<usize>().unwrap_or(1).saturating_sub(1),
            None => {
                let i = next;
                next += 1;
                i
            }
        };
        let a = args.get(idx).cloned().unwrap_or_default();
        match conv {
            'd' => out.push_str(&rf_core::php::intval(&a).to_string()),
            _ => out.push_str(&a),
        }
    }
    out
}

fn edit_link_fmt(pto: &rf_models::PostType) -> String {
    pto.args.get("_edit_link").map(to_php_string).unwrap_or_default()
}

/// `get_edit_post_link( $post, $context )` (`null` → `None`).
pub fn get_edit_post_link(ctx: &Ctx, post: PostArg<'_>, context: &str) -> Option<String> {
    let post = resolve_post(ctx, post)?;
    let action = if post.post_type == "revision" {
        ""
    } else if context == "display" {
        "&amp;action=edit"
    } else {
        "&action=edit"
    };
    let pto = rf_models::post_types::get_post_type_object(ctx, &post.post_type)?;
    if !rf_models::capabilities::current_user_can(ctx, "edit_post", &[json!(post.id)]) {
        return None;
    }
    let el = edit_link_fmt(pto);
    let link = if post.post_type == "wp_template" || post.post_type == "wp_template_part" {
        let slug = rf_core::util::urlencode(&format!(
            "{}//{}",
            rf_models::posts::site_editor::get_stylesheet(ctx),
            post.post_name
        ));
        rf_core::links::admin_url(ctx, &sprintf_edit(&el, &[post.post_type.clone(), slug]))
    } else if post.post_type == "wp_navigation" {
        rf_core::links::admin_url(ctx, &sprintf_edit(&el, &[post.id.to_string()]))
    } else if !el.is_empty() {
        rf_core::links::admin_url(ctx, &sprintf_edit(&format!("{el}{action}"), &[post.id.to_string()]))
    } else {
        String::new()
    };
    let v = apply_filters(ctx, "get_edit_post_link", json!(link), &[json!(post.id), json!(context)]);
    if v.is_null() { None } else { Some(to_php_string(&v)) }
}

/// `edit_post_link( $text, $before, $after, $post, $css_class )` (returns what PHP echoes).
pub fn edit_post_link(ctx: &Ctx, text: Option<&str>, before: &str, after: &str, post: PostArg<'_>, css_class: &str) -> String {
    let Some(post) = resolve_post(ctx, post) else { return String::new() };
    let Some(url) = get_edit_post_link(ctx, PostArg::Id(post.id), "display").filter(|u| !u.is_empty()) else {
        return String::new();
    };
    let text = text.map(|s| s.to_string()).unwrap_or_else(|| rf_l10n::__(ctx, "Edit This", "default"));
    let link = format!("<a class=\"{}\" href=\"{}\">{text}</a>", esc_attr(ctx, css_class), esc_url(ctx, &url));
    format!("{before}{}{after}", apply_filters_str(ctx, "edit_post_link", link, &[json!(post.id), json!(text)]))
}

/// `EMPTY_TRASH_DAYS` (WordPress default).
pub const EMPTY_TRASH_DAYS: i64 = 30;

/// `get_delete_post_link( $post, '', $force_delete )`.
pub fn get_delete_post_link(ctx: &Ctx, post: PostArg<'_>, force_delete: bool) -> Option<String> {
    let post = resolve_post(ctx, post)?;
    let pto = rf_models::post_types::get_post_type_object(ctx, &post.post_type)?;
    if !rf_models::capabilities::current_user_can(ctx, "delete_post", &[json!(post.id)]) {
        return None;
    }
    let action = if force_delete || EMPTY_TRASH_DAYS == 0 { "delete" } else { "trash" };
    let base = rf_core::links::admin_url(ctx, &sprintf_edit(&edit_link_fmt(pto), &[post.id.to_string()]));
    let link = add_query_arg(&[("action", Some(action))], &base);
    let link = rf_auth::nonces::wp_nonce_url(ctx, &link, &format!("{action}-post_{}", post.id), "_wpnonce");
    Some(apply_filters_str(ctx, "get_delete_post_link", link, &[json!(post.id), json!(force_delete)]))
}

/// `get_edit_comment_link( $comment_id, $context )` (`0` = the global comment).
pub fn get_edit_comment_link(ctx: &Ctx, comment_id: u64, context: &str) -> Option<String> {
    let comment = if comment_id == 0 { current_comment(ctx) } else { ok_or_log(rf_models::comments::get_comment(ctx, comment_id)) }?;
    if !rf_models::capabilities::current_user_can(ctx, "edit_comment", &[json!(comment.comment_id)]) {
        return None;
    }
    let action = if context == "display" { "comment.php?action=editcomment&amp;c=" } else { "comment.php?action=editcomment&c=" };
    let location = format!("{}{}", rf_core::links::admin_url(ctx, action), comment.comment_id);
    Some(apply_filters_str(ctx, "get_edit_comment_link", location, &[json!(comment.comment_id), json!(context)]))
}

/// `edit_comment_link( $text, $before, $after )` (returns what PHP echoes).
pub fn edit_comment_link(ctx: &Ctx, text: Option<&str>, before: &str, after: &str) -> String {
    let Some(comment) = current_comment(ctx) else { return String::new() };
    if !rf_models::capabilities::current_user_can(ctx, "edit_comment", &[json!(comment.comment_id)]) {
        return String::new();
    }
    let text = text.map(|s| s.to_string()).unwrap_or_else(|| rf_l10n::__(ctx, "Edit This", "default"));
    let href = get_edit_comment_link(ctx, comment.comment_id, "display").unwrap_or_default();
    let link = format!("<a class=\"comment-edit-link\" href=\"{}\">{text}</a>", esc_url(ctx, &href));
    format!(
        "{before}{}{after}",
        apply_filters_str(ctx, "edit_comment_link", link, &[json!(comment.comment_id), json!(text)])
    )
}

/// `get_bookmark( $link_id )->link_id`: the ID when the link exists (`null` → `None`).
fn get_bookmark_id(ctx: &Ctx, link_id: u64) -> Option<u64> {
    if link_id == 0 {
        return None;
    }
    let sql = format!("SELECT link_id FROM {} WHERE link_id = {link_id} LIMIT 1", ctx.db().t("links"));
    ok_or_log(ctx.db().get_var(&sql, ())).and_then(|v| v.parse().ok())
}

/// `get_edit_bookmark_link( $link )`. A missing bookmark yields the URL with an empty
/// `link_id`, like WordPress (`$link->link_id` on `null`).
pub fn get_edit_bookmark_link(ctx: &Ctx, link_id: u64) -> Option<String> {
    let id = get_bookmark_id(ctx, link_id);
    if !rf_models::capabilities::current_user_can(ctx, "manage_links", &[]) {
        return None;
    }
    let id_s = id.map(|i| i.to_string()).unwrap_or_default();
    let location = format!("{}{id_s}", rf_core::links::admin_url(ctx, "link.php?action=edit&amp;link_id="));
    Some(apply_filters_str(ctx, "get_edit_bookmark_link", location, &[id.map(|i| json!(i)).unwrap_or(Value::Null)]))
}

/// `edit_bookmark_link( $link, $before, $after, $bookmark )` (returns what PHP echoes).
pub fn edit_bookmark_link(ctx: &Ctx, link: &str, before: &str, after: &str, bookmark_id: u64) -> String {
    if !rf_models::capabilities::current_user_can(ctx, "manage_links", &[]) {
        return String::new();
    }
    let text = if link.is_empty() { rf_l10n::__(ctx, "Edit This", "default") } else { link.to_string() };
    let href = get_edit_bookmark_link(ctx, bookmark_id).unwrap_or_default();
    let l = format!("<a href=\"{}\">{text}</a>", esc_url(ctx, &href));
    let id = get_bookmark_id(ctx, bookmark_id).map(|i| json!(i)).unwrap_or(Value::Null);
    format!("{before}{}{after}", apply_filters_str(ctx, "edit_bookmark_link", l, &[id]))
}

/// `network_admin_url( $path, $scheme )` (single site: `admin_url()`).
pub fn network_admin_url(ctx: &Ctx, path: &str, scheme: &str) -> String {
    admin_url_scheme(ctx, path, scheme)
}

/// `user_admin_url( $path, $scheme )`.
pub fn user_admin_url(ctx: &Ctx, path: &str, scheme: &str) -> String {
    let mut url = rf_core::links::site_url_scheme(ctx, "wp-admin/user/", Some(scheme));
    if !path.is_empty() {
        url.push_str(path.trim_start_matches('/'));
    }
    apply_filters_str(ctx, "user_admin_url", url, &[json!(path), json!(scheme)])
}

/// `self_admin_url( $path, $scheme )`.
pub fn self_admin_url(ctx: &Ctx, path: &str, scheme: &str) -> String {
    let (na, ua) = {
        let e = ctx.env();
        (e.is_network_admin, e.is_user_admin)
    };
    let url = if na {
        network_admin_url(ctx, path, scheme)
    } else if ua {
        user_admin_url(ctx, path, scheme)
    } else {
        admin_url_scheme(ctx, path, scheme)
    };
    apply_filters_str(ctx, "self_admin_url", url, &[json!(path), json!(scheme)])
}

/// `get_dashboard_url( $user_id, $path, $scheme )` (single site).
pub fn get_dashboard_url(ctx: &Ctx, user_id: u64, path: &str, scheme: &str) -> String {
    let user_id = if user_id == 0 { ctx.current_user_id() } else { user_id };
    let url = admin_url_scheme(ctx, path, scheme);
    apply_filters_str(ctx, "user_dashboard_url", url, &[json!(user_id), json!(path), json!(scheme)])
}

/// `get_edit_profile_url( $user_id, $scheme )`.
pub fn get_edit_profile_url(ctx: &Ctx, user_id: u64, scheme: &str) -> String {
    let user_id = if user_id == 0 { ctx.current_user_id() } else { user_id };
    let (na, ua) = {
        let e = ctx.env();
        (e.is_network_admin, e.is_user_admin)
    };
    let url = if ua {
        user_admin_url(ctx, "profile.php", scheme)
    } else if na {
        network_admin_url(ctx, "profile.php", scheme)
    } else {
        get_dashboard_url(ctx, user_id, "profile.php", scheme)
    };
    apply_filters_str(ctx, "edit_profile_url", url, &[json!(user_id), json!(scheme)])
}

/// `get_edit_user_link( $user_id )` (`0` = the current user).
pub fn get_edit_user_link(ctx: &Ctx, user_id: u64) -> String {
    let user_id = if user_id == 0 { ctx.current_user_id() } else { user_id };
    if user_id == 0 || !rf_models::capabilities::current_user_can(ctx, "edit_user", &[json!(user_id)]) {
        return String::new();
    }
    let Some(user) = ok_or_log(rf_models::users::get_userdata(ctx, user_id)) else { return String::new() };
    let link = if ctx.current_user_id() == user.id {
        get_edit_profile_url(ctx, user.id, "admin")
    } else {
        let id = user.id.to_string();
        add_query_arg(&[("user_id", Some(id.as_str()))], &self_admin_url(ctx, "user-edit.php", "admin"))
    };
    apply_filters_str(ctx, "get_edit_user_link", link, &[json!(user.id)])
}

/// `get_the_title( $post )` (local port used when no bridge is installed).
pub fn get_the_title_local(ctx: &Ctx, post: &Post) -> String {
    let mut title = post.post_title.clone();
    if !ctx.is_admin() {
        if !post.post_password.is_empty() {
            let fmt = rf_l10n::__(ctx, "Protected: %s", "default");
            let fmt = apply_filters_str(ctx, "protected_title_format", fmt, &[post_v(post)]);
            title = fmt.replacen("%s", &title, 1);
        } else if post.post_status == "private" {
            let fmt = rf_l10n::__(ctx, "Private: %s", "default");
            let fmt = apply_filters_str(ctx, "private_title_format", fmt, &[post_v(post)]);
            title = fmt.replacen("%s", &title, 1);
        }
    }
    apply_filters_str(ctx, "the_title", title, &[json!(post.id)])
}

/// `the_title_attribute( array( 'echo' => false, 'post' => $post ) )`.
pub fn the_title_attribute(ctx: &Ctx, post: &Post) -> String {
    let title = crate::query::get_the_title(ctx, post);
    if title.is_empty() {
        return String::new();
    }
    esc_attr(ctx, &rf_formatting::phpfn::strip_tags(&title))
}

// ---------------------------------------------------------------------------------------
// Canonical URL, shortlinks, privacy policy.
// ---------------------------------------------------------------------------------------

/// `wp_get_canonical_url( $post )` (`false` → `None`).
pub fn wp_get_canonical_url(ctx: &Ctx, post: PostArg<'_>) -> Option<String> {
    let post = resolve_post(ctx, post)?;
    if ok_or_log(rf_models::posts::get_post_status_of(ctx, &post)) != "publish" {
        return None;
    }
    let mut canonical = get_permalink_of(ctx, &post, false)?;
    let mq = main_query(ctx);
    if post.id == mq.queried_object_id() {
        let page = crate::query::get_query_var_int(ctx, "page");
        if page >= 2 {
            canonical = if opt_str(ctx, "permalink_structure").is_empty() {
                add_query_arg(&[("page", Some(&page.to_string()))], &canonical)
            } else {
                trailingslashit(&canonical) + &user_trailingslashit(ctx, &page.to_string(), "single_paged")
            };
        }
        let cpage = crate::query::get_query_var_int(ctx, "cpage");
        if cpage > 0 {
            canonical = crate::nav::get_comments_pagenum_link(ctx, cpage, 0);
        }
    }
    let v = apply_filters(ctx, "get_canonical_url", json!(canonical), &[post_v(&post)]);
    if truthy(&v) { Some(to_php_string(&v)) } else { None }
}

/// `rel_canonical()` (returns what PHP echoes; hooked to `wp_head`).
pub fn rel_canonical(ctx: &Ctx) -> String {
    let mq = main_query(ctx);
    if !mq.is_singular() {
        return String::new();
    }
    let id = mq.queried_object_id();
    if id == 0 {
        return String::new();
    }
    match wp_get_canonical_url(ctx, PostArg::Id(id)) {
        Some(url) => format!("<link rel=\"canonical\" href=\"{}\" />\n", esc_url(ctx, &url)),
        None => String::new(),
    }
}

/// `wp_get_shortlink( $id, $context, $allow_slugs )`. `id` 0 = current post / query.
pub fn wp_get_shortlink(ctx: &Ctx, id: u64, context: &str, allow_slugs: bool) -> String {
    let pre = apply_filters(ctx, "pre_get_shortlink", json!(false), &[json!(id), json!(context), json!(allow_slugs)]);
    if pre != json!(false) {
        return to_php_string(&pre);
    }
    let mut post_id = 0u64;
    let mq = main_query(ctx);
    if context == "query" && mq.is_singular() {
        post_id = mq.queried_object_id();
    } else if context == "post"
        && let Some(p) = resolve_post(ctx, PostArg::Id(id)) {
            post_id = p.id;
        }
    let mut shortlink = String::new();
    if post_id > 0
        && let Some(post) = ok_or_log(rf_models::posts::get_post(ctx, post_id)) {
            let public = rf_models::post_types::get_post_type_object(ctx, &post.post_type).is_some_and(|p| p.public);
            if post.post_type == "page"
                && opt_str(ctx, "show_on_front") == "page"
                && opt_int(ctx, "page_on_front") == post.id as i64
            {
                shortlink = home_url(ctx, "/");
            } else if public {
                shortlink = home_url(ctx, &format!("?p={post_id}"));
            }
        }
    apply_filters_str(ctx, "get_shortlink", shortlink, &[json!(id), json!(context), json!(allow_slugs)])
}

/// `wp_shortlink_wp_head()` (returns what PHP echoes).
pub fn wp_shortlink_wp_head(ctx: &Ctx) -> String {
    let s = wp_get_shortlink(ctx, 0, "query", true);
    if s.is_empty() {
        return String::new();
    }
    format!("<link rel='shortlink' href='{}' />\n", esc_url(ctx, &s))
}

/// `wp_shortlink_header()`: adds the `Link: <...>; rel=shortlink` header.
pub fn wp_shortlink_header(ctx: &Ctx) {
    let s = wp_get_shortlink(ctx, 0, "query", true);
    if s.is_empty() {
        return;
    }
    // `header( 'Link: <' . $shortlink . '>; rel=shortlink', false )`: the raw (filtered) URL.
    ctx.add_header("Link", &format!("<{s}>; rel=shortlink"));
}

/// `the_shortlink( $text, $title, $before, $after )` (returns what PHP echoes).
pub fn the_shortlink(ctx: &Ctx, text: &str, title: &str, before: &str, after: &str) -> String {
    let id = current_post(ctx).map(|p| p.id).unwrap_or(0);
    let text = if text.is_empty() { rf_l10n::__(ctx, "This is the short link.", "default") } else { text.to_string() };
    let shortlink = wp_get_shortlink(ctx, id, "post", true);
    if shortlink.is_empty() {
        return String::new();
    }
    let link = format!("<a rel=\"shortlink\" href=\"{}\">{text}</a>", esc_url(ctx, &shortlink));
    let link = apply_filters_str(ctx, "the_shortlink", link, &[json!(shortlink), json!(text), json!(title)]);
    format!("{before}{link}{after}")
}

/// `get_privacy_policy_url()`.
pub fn get_privacy_policy_url(ctx: &Ctx) -> String {
    let mut url = String::new();
    let pid = opt_int(ctx, "wp_page_for_privacy_policy");
    if pid > 0
        && let Some(p) = ok_or_log(rf_models::posts::get_post(ctx, pid as u64))
            && ok_or_log(rf_models::posts::get_post_status_of(ctx, &p)) == "publish" {
                url = get_permalink_of(ctx, &p, false).unwrap_or_default();
            }
    apply_filters_str(ctx, "privacy_policy_url", url, &[json!(pid)])
}

/// `get_the_privacy_policy_link( $before, $after )`.
pub fn get_the_privacy_policy_link(ctx: &Ctx, before: &str, after: &str) -> String {
    let url = get_privacy_policy_url(ctx);
    let pid = opt_int(ctx, "wp_page_for_privacy_policy");
    let title = if pid > 0 {
        ok_or_log(rf_models::posts::get_post(ctx, pid as u64))
            .map(|p| crate::query::get_the_title(ctx, &p))
            .unwrap_or_default()
    } else {
        String::new()
    };
    let mut link = String::new();
    if !url.is_empty() && !title.is_empty() {
        link = format!("<a class=\"privacy-policy-link\" href=\"{}\" rel=\"privacy-policy\">{}</a>", esc_url(ctx, &url), esc_html(ctx, &title));
    }
    let link = apply_filters_str(ctx, "the_privacy_policy_link", link, &[json!(url)]);
    if link.is_empty() { String::new() } else { format!("{before}{link}{after}") }
}

/// `the_privacy_policy_link( $before, $after )` (returns what PHP echoes).
pub fn the_privacy_policy_link(ctx: &Ctx, before: &str, after: &str) -> String {
    get_the_privacy_policy_link(ctx, before, after)
}
