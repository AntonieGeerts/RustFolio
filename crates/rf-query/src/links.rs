//! The pluggable [`LinkProvider`] slot: every URL the query / template-tag layer needs
//! (post permalinks, term links, author posts URLs, date archive links, post type archive
//! links, pagination links, `user_trailingslashit()`).
//!
//! The default provider ([`PlainLinks`]) produces WordPress' *plain* permalinks
//! (`?p=ID`, `?cat=ID`, `?author=ID`, `?m=YYYYMM` ...), which is exactly what WordPress
//! outputs when `permalink_structure` is empty. The rewrite crate installs its own provider
//! with [`set_link_provider`] to produce pretty permalinks. Providers return the *unfiltered*
//! link; the public functions of this module apply the WordPress filters (`term_link`,
//! `year_link`, `author_link` ...), so providers must not.

use crate::util::vs;
use rf_core::hooks::apply_filters_str;
use rf_core::links::home_url;
use rf_core::options::{get_option, get_option_str};
use rf_core::php::truthy;
use rf_core::{AppBuilder, Ctx, Value, json};
use rf_models::{Post, Term};
use std::sync::Arc;

/// Link generation strategy. Every method has the plain-permalink default.
pub trait LinkProvider: Send + Sync {
    /// `get_permalink( $post, $leavename )` *including* its `post_link` / `page_link` /
    /// `attachment_link` / `post_type_link` filters (like rf-models' plain fallback).
    fn permalink(&self, ctx: &Ctx, post: &Post, leavename: bool) -> String {
        plain_permalink(ctx, post, leavename)
    }
    /// The unfiltered term link (`$wp_rewrite->get_extra_permastruct()` based).
    fn term_link(&self, ctx: &Ctx, term: &Term) -> String {
        let t = rf_models::taxonomies::get_taxonomy(ctx, &term.taxonomy);
        let qv = t
            .as_ref()
            .map(|t| t.query_var.clone())
            .unwrap_or(Value::Bool(false));
        let l = if term.taxonomy == "category" {
            format!("?cat={}", term.term_id)
        } else if truthy(&qv) {
            format!("?{}={}", vs(&qv), term.slug)
        } else {
            format!("?taxonomy={}&term={}", term.taxonomy, term.slug)
        };
        home_url(ctx, &l)
    }
    /// The unfiltered author posts URL.
    fn author_posts_url(&self, ctx: &Ctx, author_id: u64, _author_nicename: &str) -> String {
        format!("{}?author={author_id}", home_url(ctx, "/"))
    }
    /// The unfiltered year archive link.
    fn year_link(&self, ctx: &Ctx, year: i64) -> String {
        home_url(ctx, &format!("?m={year}"))
    }
    /// The unfiltered month archive link.
    fn month_link(&self, ctx: &Ctx, year: i64, month: i64) -> String {
        home_url(ctx, &format!("?m={year}{month:02}"))
    }
    /// The unfiltered day archive link.
    fn day_link(&self, ctx: &Ctx, year: i64, month: i64, day: i64) -> String {
        home_url(ctx, &format!("?m={year}{month:02}{day:02}"))
    }
    /// The unfiltered archive link of a post type with `has_archive` (not `post`).
    fn post_type_archive_link(&self, ctx: &Ctx, post_type: &str) -> String {
        home_url(ctx, &format!("?post_type={post_type}"))
    }
    /// The unfiltered, unescaped `get_pagenum_link( $pagenum )` result.
    fn pagenum_link(&self, ctx: &Ctx, pagenum: i64) -> String {
        plain_pagenum_link(ctx, pagenum)
    }
    /// The unfiltered `get_term_feed_link()` (`feed` is never empty).
    fn term_feed_link(&self, ctx: &Ctx, term: &Term, feed: &str) -> String {
        let l = match term.taxonomy.as_str() {
            "category" => format!("?feed={feed}&amp;cat={}", term.term_id),
            "post_tag" => format!("?feed={feed}&amp;tag={}", term.slug),
            tax => {
                let qv = rf_models::taxonomies::get_taxonomy(ctx, tax)
                    .map(|t| vs(&t.query_var))
                    .unwrap_or_default();
                format!("?feed={feed}&amp;{qv}={}", term.slug)
            }
        };
        home_url(ctx, &l)
    }
    /// The unfiltered `get_author_feed_link()` (`feed` is never empty).
    fn author_feed_link(&self, ctx: &Ctx, author_id: u64, feed: &str) -> String {
        home_url(ctx, &format!("?feed={feed}&amp;author={author_id}"))
    }
    /// `user_trailingslashit()` before its filter.
    fn user_trailingslashit(&self, ctx: &Ctx, url: &str, _kind: &str) -> String {
        if get_option_str(ctx, "permalink_structure").ends_with('/') {
            rf_core::util::trailingslashit(url)
        } else {
            rf_core::util::untrailingslashit(url)
        }
    }
    /// `$wp_rewrite->use_trailing_slashes`.
    fn use_trailing_slashes(&self, ctx: &Ctx) -> bool {
        get_option_str(ctx, "permalink_structure").ends_with('/')
    }
    /// `$wp_rewrite->using_index_permalinks()`.
    fn using_index_permalinks(&self, ctx: &Ctx) -> bool {
        get_option_str(ctx, "permalink_structure")
            .trim_start_matches('/')
            .starts_with("index.php")
    }
    /// `$wp_rewrite->pagination_base`.
    fn pagination_base(&self, _ctx: &Ctx) -> String {
        "page".into()
    }
    /// `$wp_rewrite->using_permalinks()`.
    fn using_permalinks(&self, ctx: &Ctx) -> bool {
        !get_option_str(ctx, "permalink_structure").is_empty()
    }
    /// `$wp_rewrite->get_search_permastruct()` (`""` with plain permalinks).
    fn search_permastruct(&self, _ctx: &Ctx) -> String {
        String::new()
    }
    /// `$wp_rewrite->get_feed_permastruct()` (`""` with plain permalinks).
    fn feed_permastruct(&self, _ctx: &Ctx) -> String {
        String::new()
    }
    /// `$wp_rewrite->get_comment_feed_permastruct()` (`""` with plain permalinks).
    fn comment_feed_permastruct(&self, _ctx: &Ctx) -> String {
        String::new()
    }
    /// `_get_page_link( $post )` *including* its `_get_page_link` filter (the page's own
    /// link, even for the static front page).
    fn page_link_raw(&self, ctx: &Ctx, post: &Post) -> String {
        let l = home_url(ctx, &format!("?page_id={}", post.id));
        apply_filters_str(ctx, "_get_page_link", l, &[json!(post.id)])
    }
}

/// The plain-permalink provider (WordPress with `permalink_structure` = '').
#[derive(Debug, Default, Clone, Copy)]
pub struct PlainLinks;
impl LinkProvider for PlainLinks {}

/// Boot registry holding the active provider.
#[derive(Clone)]
pub struct LinkRegistry {
    pub provider: Arc<dyn LinkProvider>,
}

impl Default for LinkRegistry {
    fn default() -> Self {
        LinkRegistry {
            provider: Arc::new(PlainLinks),
        }
    }
}

/// Install a link provider (call at boot, after [`crate::register`]).
pub fn set_link_provider(b: &mut AppBuilder, provider: Arc<dyn LinkProvider>) {
    b.registry::<LinkRegistry>().provider = provider;
}

/// The active provider.
pub fn provider(ctx: &Ctx) -> Arc<dyn LinkProvider> {
    ctx.reg::<LinkRegistry>()
        .map(|r| r.provider.clone())
        .unwrap_or_else(|| Arc::new(PlainLinks))
}

/// The plain `get_permalink()` (with its filters), as WordPress computes it without
/// pretty permalinks.
pub fn plain_permalink(ctx: &Ctx, post: &Post, leavename: bool) -> String {
    let home = |p: &str| home_url(ctx, p);
    match post.post_type.as_str() {
        "page" => {
            let l = if get_option_str(ctx, "show_on_front") == "page"
                && rf_core::php::value_intval(&get_option(ctx, "page_on_front")) == post.id as i64
            {
                home("/")
            } else {
                apply_filters_str(
                    ctx,
                    "_get_page_link",
                    home(&format!("?page_id={}", post.id)),
                    &[json!(post.id)],
                )
            };
            apply_filters_str(ctx, "page_link", l, &[json!(post.id), json!(false)])
        }
        "attachment" => {
            let l = home(&format!("/?attachment_id={}", post.id));
            apply_filters_str(ctx, "attachment_link", l, &[json!(post.id)])
        }
        "post" => {
            let l = home(&format!("?p={}", post.id));
            apply_filters_str(ctx, "post_link", l, &[post.to_value(), json!(leavename)])
        }
        _ => {
            // get_post_permalink(): rf-models implements the plain form.
            let pt = rf_models::post_types::get_post_type_object(ctx, &post.post_type).cloned();
            let force_plain =
                rf_models::posts::insert::wp_force_plain_post_permalink(ctx, post, false)
                    .unwrap_or(true);
            let mut slug = post.post_name.clone();
            if pt.as_ref().is_some_and(|p| p.hierarchical) {
                slug = rf_models::posts::query::get_page_uri(ctx, post.id)
                    .ok()
                    .flatten()
                    .unwrap_or_default();
            }
            let qv = pt.map(|p| p.query_var).unwrap_or(Value::Bool(false));
            let l = if truthy(&qv) && !force_plain {
                format!("?{}={}", vs(&qv), rf_core::util::urlencode(&slug))
            } else {
                format!(
                    "?post_type={}&p={}",
                    rf_core::util::urlencode(&post.post_type),
                    post.id
                )
            };
            apply_filters_str(
                ctx,
                "post_type_link",
                home(&l),
                &[post.to_value(), json!(leavename), json!(false)],
            )
        }
    }
}

/// The plain branch of `get_pagenum_link()` (before filter / escaping).
pub fn plain_pagenum_link(ctx: &Ctx, pagenum: i64) -> String {
    let uri = request_uri(ctx);
    let mut request = rf_core::util::remove_query_arg(&["paged"], &uri);
    let home = home_url(ctx, "");
    let home_root = home
        .split("://")
        .nth(1)
        .and_then(|r| r.find('/').map(|i| r[i..].to_string()))
        .unwrap_or_default();
    if !home_root.is_empty()
        && request
            .to_lowercase()
            .starts_with(&home_root.to_lowercase())
    {
        request = request[home_root.len()..].to_string();
    }
    let request = request.trim_start_matches('/').to_string();
    let base = rf_core::util::trailingslashit(&home);
    if pagenum > 1 {
        rf_core::util::add_query_arg(
            &[("paged", Some(&pagenum.to_string()))],
            &format!("{base}{request}"),
        )
    } else {
        format!("{base}{request}")
    }
}

/// `$_SERVER['REQUEST_URI']` of the current request.
pub fn request_uri(ctx: &Ctx) -> String {
    ctx.request_uri()
}

/// `get_permalink( $post, $leavename )` through the provider.
pub fn get_permalink(ctx: &Ctx, post: &Post) -> String {
    provider(ctx).permalink(ctx, post, false)
}

/// `get_permalink( $id )`; `None` = `false` (no such post).
pub fn get_permalink_by_id(ctx: &Ctx, id: u64) -> Option<String> {
    let p = rf_models::posts::get_post(ctx, id).ok().flatten()?;
    Some(get_permalink(ctx, &p))
}

/// `get_term_link( $term )` with its `tag_link` / `category_link` / `term_link` filters.
pub fn get_term_link(ctx: &Ctx, term: &Term) -> String {
    let mut l = provider(ctx).term_link(ctx, term);
    if term.taxonomy == "post_tag" {
        l = apply_filters_str(ctx, "tag_link", l, &[json!(term.term_id)]);
    } else if term.taxonomy == "category" {
        l = apply_filters_str(ctx, "category_link", l, &[json!(term.term_id)]);
    }
    apply_filters_str(
        ctx,
        "term_link",
        l,
        &[rf_models::terms::term_to_value(term), json!(term.taxonomy)],
    )
}

/// `get_category_link( $category_id )`.
pub fn get_category_link(ctx: &Ctx, cat_id: u64) -> String {
    match rf_models::terms::get_term(ctx, cat_id, "category")
        .ok()
        .flatten()
    {
        Some(t) => get_term_link(ctx, &t),
        None => String::new(),
    }
}

/// `get_tag_link( $tag_id )`.
pub fn get_tag_link(ctx: &Ctx, tag_id: u64) -> String {
    match rf_models::terms::get_term(ctx, tag_id, "post_tag")
        .ok()
        .flatten()
    {
        Some(t) => get_term_link(ctx, &t),
        None => String::new(),
    }
}

/// `get_author_posts_url( $author_id, $author_nicename )` (with `author_link`).
pub fn get_author_posts_url(ctx: &Ctx, author_id: u64, author_nicename: &str) -> String {
    let mut nicename = author_nicename.to_string();
    let prov = provider(ctx);
    if nicename.is_empty()
        && prov.using_permalinks(ctx)
        && let Some(u) = rf_models::users::get_userdata(ctx, author_id)
            .ok()
            .flatten()
    {
        nicename = u.user_nicename;
    }
    let l = prov.author_posts_url(ctx, author_id, &nicename);
    apply_filters_str(ctx, "author_link", l, &[json!(author_id), json!(nicename)])
}

fn now_part(ctx: &Ctx, f: &str) -> i64 {
    rf_core::php::intval(&rf_l10n::current_time(ctx, f, false))
}

/// `get_year_link( $year )` (`0` = current year).
pub fn get_year_link(ctx: &Ctx, year: i64) -> String {
    let y = if year == 0 { now_part(ctx, "Y") } else { year };
    let l = provider(ctx).year_link(ctx, y);
    apply_filters_str(ctx, "year_link", l, &[json!(y)])
}

/// `get_month_link( $year, $month )` (`0` = current).
pub fn get_month_link(ctx: &Ctx, year: i64, month: i64) -> String {
    let y = if year == 0 { now_part(ctx, "Y") } else { year };
    let m = if month == 0 {
        now_part(ctx, "m")
    } else {
        month
    };
    let l = provider(ctx).month_link(ctx, y, m);
    apply_filters_str(ctx, "month_link", l, &[json!(y), json!(m)])
}

/// `get_day_link( $year, $month, $day )` (`0` = current).
pub fn get_day_link(ctx: &Ctx, year: i64, month: i64, day: i64) -> String {
    let y = if year == 0 { now_part(ctx, "Y") } else { year };
    let m = if month == 0 {
        now_part(ctx, "m")
    } else {
        month
    };
    let d = if day == 0 { now_part(ctx, "j") } else { day };
    let l = provider(ctx).day_link(ctx, y, m, d);
    apply_filters_str(ctx, "day_link", l, &[json!(y), json!(m), json!(d)])
}

/// `get_post_type_archive_link( $post_type )` (`None` = `false`).
pub fn get_post_type_archive_link(ctx: &Ctx, post_type: &str) -> Option<String> {
    let obj = rf_models::post_types::get_post_type_object(ctx, post_type)?;
    if post_type == "post" {
        let pfp = rf_core::php::absint(&get_option(ctx, "page_for_posts"));
        let l = if get_option_str(ctx, "show_on_front") == "page" && pfp > 0 {
            get_permalink_by_id(ctx, pfp).unwrap_or_default()
        } else {
            home_url(ctx, "")
        };
        return Some(apply_filters_str(
            ctx,
            "post_type_archive_link",
            l,
            &[json!(post_type)],
        ));
    }
    if !truthy(&obj.has_archive) {
        return None;
    }
    let l = provider(ctx).post_type_archive_link(ctx, post_type);
    Some(apply_filters_str(
        ctx,
        "post_type_archive_link",
        l,
        &[json!(post_type)],
    ))
}

/// `get_pagenum_link( $pagenum, $escape )`.
pub fn get_pagenum_link(ctx: &Ctx, pagenum: i64, escape: bool) -> String {
    let l = provider(ctx).pagenum_link(ctx, pagenum);
    let l = apply_filters_str(ctx, "get_pagenum_link", l, &[json!(pagenum)]);
    if escape {
        rf_formatting::escape::esc_url(ctx, &l)
    } else {
        rf_formatting::escape::sanitize_url(ctx, &l, None)
    }
}

/// `user_trailingslashit( $url, $type_of_url )`.
pub fn user_trailingslashit(ctx: &Ctx, url: &str, kind: &str) -> String {
    let l = provider(ctx).user_trailingslashit(ctx, url, kind);
    apply_filters_str(ctx, "user_trailingslashit", l, &[json!(kind)])
}

/// `_post_format_link()` (`term_link` filter for `post_format` terms).
pub fn post_format_link(ctx: &Ctx, link: &str, term: &Term) -> String {
    if term.taxonomy != "post_format" {
        return link.to_string();
    }
    let short = term.slug.replace("post-format-", "");
    if provider(ctx).using_permalinks(ctx) {
        link.replace(&format!("/{}", term.slug), &format!("/{short}"))
    } else {
        link.replace(
            &format!("?post_format={}", term.slug),
            &format!("?post_format={short}"),
        )
    }
}

/// The function installed into rf-models' `ContentBridges::get_permalink`.
pub(crate) fn bridge_permalink(ctx: &Ctx, post: &Post) -> String {
    get_permalink(ctx, post)
}

/// `get_author_feed_link( $author_id, $feed )`.
pub fn get_author_feed_link(ctx: &Ctx, author_id: u64, feed: &str) -> String {
    let feed = if feed.is_empty() {
        crate::query::get_default_feed(ctx)
    } else {
        feed.to_string()
    };
    let link = provider(ctx).author_feed_link(ctx, author_id, &feed);
    apply_filters_str(ctx, "author_feed_link", link, &[json!(feed)])
}

/// `_post_format_request( $qvs )` (the `request` filter): maps `post_format=aside` to the
/// `post-format-aside` term slug and, outside the admin, sets `post_type` to the
/// taxonomy's object types.
pub fn post_format_request(ctx: &Ctx, qvs: Value) -> Value {
    let Value::Object(mut m) = qvs else {
        return qvs;
    };
    let Some(pf) = m.get("post_format").cloned() else {
        return Value::Object(m);
    };
    const SLUGS: [&str; 10] = [
        "standard", "aside", "chat", "gallery", "link", "image", "quote", "status", "video",
        "audio",
    ];
    let s = vs(&pf);
    if SLUGS.contains(&s.as_str()) {
        m.insert("post_format".into(), json!(format!("post-format-{s}")));
    }
    if !ctx.is_admin() {
        let ot = rf_models::taxonomies::get_taxonomy(ctx, "post_format")
            .map(|t| t.object_type.clone())
            .unwrap_or_default();
        m.insert("post_type".into(), json!(ot));
    }
    Value::Object(m)
}

/// `get_search_link( $query )` (`""` = the current search query).
pub fn get_search_link(ctx: &Ctx, query: &str) -> String {
    let search = if query.is_empty() {
        crate::general_template::get_search_query(ctx, false)
    } else {
        rf_formatting::phpfn::stripslashes(query)
    };
    let permastruct = provider(ctx).search_permastruct(ctx);
    let (link, search) = if permastruct.is_empty() {
        (
            home_url(ctx, &format!("?s={}", rf_core::util::urlencode(&search))),
            search,
        )
    } else {
        let search = rf_core::util::urlencode(&search).replace("%2F", "/");
        let l = permastruct.replace("%search%", &search);
        (
            home_url(ctx, &user_trailingslashit(ctx, &l, "search")),
            search,
        )
    };
    apply_filters_str(ctx, "search_link", link, &[json!(search)])
}

/// `get_search_feed_link( $search_query, $feed )`.
pub fn get_search_feed_link(ctx: &Ctx, search_query: &str, feed: &str) -> String {
    let link = get_search_link(ctx, search_query);
    let feed = default_feed_if_empty(ctx, feed);
    let link = if provider(ctx).search_permastruct(ctx).is_empty() {
        rf_core::util::add_query_arg(&[("feed", Some(&feed))], &link)
    } else {
        format!("{}feed/{feed}/", rf_core::util::trailingslashit(&link))
    };
    apply_filters_str(
        ctx,
        "search_feed_link",
        link,
        &[json!(feed), json!("posts")],
    )
}

/// `get_search_comments_feed_link( $search_query, $feed )`.
pub fn get_search_comments_feed_link(ctx: &Ctx, search_query: &str, feed: &str) -> String {
    let feed = default_feed_if_empty(ctx, feed);
    let link = get_search_feed_link(ctx, search_query, &feed);
    let link = if provider(ctx).search_permastruct(ctx).is_empty() {
        rf_core::util::add_query_arg(&[("feed", Some(&format!("comments-{feed}")))], &link)
    } else {
        rf_core::util::add_query_arg(&[("withcomments", Some("1"))], &link)
    };
    apply_filters_str(
        ctx,
        "search_feed_link",
        link,
        &[json!(feed), json!("comments")],
    )
}

fn default_feed_if_empty(ctx: &Ctx, feed: &str) -> String {
    if feed.is_empty() {
        crate::query::get_default_feed(ctx)
    } else {
        feed.to_string()
    }
}

/// `get_feed_link( $feed )`: the site feed (`comments_*` for the comments feed).
pub fn get_feed_link(ctx: &Ctx, feed: &str) -> String {
    let p = provider(ctx);
    let mut permalink = p.feed_permastruct(ctx);
    let mut feed = feed.to_string();
    let output = if !permalink.is_empty() {
        if feed.contains("comments_") {
            feed = feed.replace("comments_", "");
            permalink = p.comment_feed_permastruct(ctx);
        }
        if crate::query::get_default_feed(ctx) == feed {
            feed.clear();
        }
        let permalink = permalink.replace("%feed%", &feed);
        let mut collapsed = String::with_capacity(permalink.len() + 1);
        for ch in format!("/{permalink}").chars() {
            if ch == '/' && collapsed.ends_with('/') {
                continue;
            }
            collapsed.push(ch);
        }
        home_url(ctx, &user_trailingslashit(ctx, &collapsed, "feed"))
    } else {
        if feed.is_empty() {
            feed = crate::query::get_default_feed(ctx);
        }
        if feed.contains("comments_") {
            feed = feed.replace("comments_", "comments-");
        }
        home_url(ctx, &format!("?feed={feed}"))
    };
    apply_filters_str(ctx, "feed_link", output, &[json!(feed)])
}

/// `get_post_comments_feed_link( $post_id, $feed )` (`0` = the current post).
pub fn get_post_comments_feed_link(ctx: &Ctx, post_id: u64, feed: &str) -> String {
    let post_id = if post_id == 0 {
        crate::post_template::get_the_id(ctx).unwrap_or(0)
    } else {
        post_id
    };
    let feed = default_feed_if_empty(ctx, feed);
    let Some(post) = crate::post_template::post_by_id(ctx, post_id) else {
        return String::new();
    };
    let post_id = post.id;
    let unattached = post.post_type == "attachment" && post.post_parent == 0;
    let default_feed = crate::query::get_default_feed(ctx);
    let url = if !get_option_str(ctx, "permalink_structure").is_empty() {
        let url = if get_option_str(ctx, "show_on_front") == "page"
            && rf_core::php::value_intval(&get_option(ctx, "page_on_front")) == post_id as i64
        {
            provider(ctx).page_link_raw(ctx, &post)
        } else {
            get_permalink(ctx, &post)
        };
        if unattached {
            let mut u = home_url(ctx, "/feed/");
            if default_feed != feed {
                u.push_str(&format!("{feed}/"));
            }
            rf_core::util::add_query_arg(&[("attachment_id", Some(&post_id.to_string()))], &u)
        } else {
            let mut u = format!("{}feed", rf_core::util::trailingslashit(&url));
            if default_feed != feed {
                u.push_str(&format!("/{feed}"));
            }
            user_trailingslashit(ctx, &u, "single_feed")
        }
    } else {
        let key = if unattached {
            "attachment_id"
        } else if post.post_type == "page" {
            "page_id"
        } else {
            "p"
        };
        rf_core::util::add_query_arg_values(
            &[("feed", Some(json!(feed))), (key, Some(json!(post_id)))],
            &home_url(ctx, "/"),
        )
    };
    apply_filters_str(ctx, "post_comments_feed_link", url, &[])
}

/// `get_post_type_archive_feed_link( $post_type, $feed )` (`None` = `false`).
pub fn get_post_type_archive_feed_link(ctx: &Ctx, post_type: &str, feed: &str) -> Option<String> {
    let default_feed = crate::query::get_default_feed(ctx);
    let feed = if feed.is_empty() {
        default_feed.clone()
    } else {
        feed.to_string()
    };
    let link = get_post_type_archive_link(ctx, post_type)?;
    let obj = rf_models::post_types::get_post_type_object(ctx, post_type)?;
    let feeds = obj.rewrite.is_object() && truthy(obj.rewrite.get("feeds").unwrap_or(&Value::Null));
    let link = if !get_option_str(ctx, "permalink_structure").is_empty() && feeds {
        let mut l = format!("{}feed/", rf_core::util::trailingslashit(&link));
        if feed != default_feed {
            l.push_str(&format!("{feed}/"));
        }
        l
    } else {
        rf_core::util::add_query_arg(&[("feed", Some(&feed))], &link)
    };
    Some(apply_filters_str(
        ctx,
        "post_type_archive_feed_link",
        link,
        &[json!(feed)],
    ))
}

/// `feed_content_type( $type )` (`""` = the default feed).
pub fn feed_content_type(ctx: &Ctx, type_: &str) -> String {
    let t = default_feed_if_empty(ctx, type_);
    let ct = match t.as_str() {
        "rss" | "rss2" => "application/rss+xml",
        "rss-http" => "text/xml",
        "atom" => "application/atom+xml",
        "rdf" => "application/rdf+xml",
        _ => "application/octet-stream",
    };
    apply_filters_str(ctx, "feed_content_type", ct.to_string(), &[json!(t)])
}
